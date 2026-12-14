//! The downloads of the Storage Server: the buttons of its page and the tiles of its docs page.
//!
//! The data is at the top of `doc/storage_pages/storage_server.toml`: where the files are
//! (`[downloads]`), one `[[download]]` for each button, and the files that have no button
//! (`[[extra_file]]`). The files are not in this repository.
//! A job of the private repository builds them and puts them, as the assets of one release, into a
//! public repository that holds nothing else (`.github/workflows/storage-publish.yml` there).
//! The links are computed from the repository and the stable tag of that release, so the site build
//! needs no network and no access to the private repository.
//!
//! A file that is not published (yet) must not be a dead link. The build lists the pages that link the release in
//! `release-downloads.json` (`docgen::release_downloads`), and the deploy of the site (rust.yml) asks GitHub which
//! assets the release has and runs `scripts/prune_dead_release_links.py` on those pages. A button whose file is
//! missing becomes a disabled button that says "Not yet available". The tile of a file becomes the grey box of the
//! apps, with the heading and the same words.
//!
//! The name of the repository is written once, in `repo` of the data file. Everything else reads it from there.

use crate::docgen::{apps, product_page};
use crate::l10n;
use serde_derive::Deserialize;
use crate::docgen::example_block::esc;

/// Where the files are.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// `owner/name` of the public repository that holds the release.
    pub repo: String,
    /// The tag of the release whose assets are the newest files. It is stable: the files change, the
    /// address does not.
    pub tag: String,
    /// The file with the SHA-256 of every other file.
    pub checksums: File,
}

/// One file of a release: the words of its link and its name in the release.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct File {
    /// The words of the link.
    pub name: String,
    /// The name of the file in the release.
    pub file: String,
}

/// One button. Its first file is what the button downloads. The other files of the download are
/// listed on the docs page.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Download {
    /// The words on the button.
    pub label: String,
    pub files: Vec<File>,
}

fn plain_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Everything that is wrong with the data of the buttons.
pub fn problems(settings: &Option<Settings>, downloads: &[Download], extra: &[File]) -> Vec<String> {
    let mut out = Vec::new();
    let Some(s) = settings else {
        if !downloads.is_empty() || !extra.is_empty() {
            out.push("[[download]] needs the [downloads] table (repo, tag)".to_string());
        }
        return out;
    };
    let repo_ok = s.repo.split('/').count() == 2 && s.repo.split('/').all(plain_name);
    if !repo_ok {
        out.push(format!("[downloads] repo `{}` is not owner/name", s.repo));
    }
    if !plain_name(&s.tag) {
        out.push(format!("[downloads] tag `{}` is not a plain tag", s.tag));
    }
    let mut files: Vec<&str> = vec![s.checksums.file.as_str()];
    let check_file = |what: &str, f: &File, out: &mut Vec<String>| {
        if f.name.trim().is_empty() || !f.name.is_ascii() {
            out.push(format!("{what}: a file needs words in ASCII for its link"));
        }
        if !plain_name(&f.file) {
            out.push(format!("{what}: `{}` is not a plain file name", f.file));
        }
    };
    check_file("[downloads] checksums", &s.checksums, &mut out);
    for d in downloads {
        let what = format!("`{}`", d.label);
        if d.label.trim().is_empty() || !d.label.is_ascii() {
            out.push("a download needs a label in ASCII".to_string());
        }
        if d.files.is_empty() {
            out.push(format!("{what}: no file"));
        }
        for f in &d.files {
            check_file(&what, f, &mut out);
            if files.contains(&f.file.as_str()) {
                out.push(format!("{what}: `{}` is listed twice", f.file));
            }
            files.push(&f.file);
        }
    }
    for f in extra {
        check_file("[[extra_file]]", f, &mut out);
        if files.contains(&f.file.as_str()) {
            out.push(format!("[[extra_file]]: `{}` is listed twice", f.file));
        }
        files.push(&f.file);
    }
    let mut labels: Vec<&str> = Vec::new();
    for d in downloads {
        if labels.contains(&d.label.as_str()) {
            out.push(format!("`{}` is listed twice", d.label));
        }
        labels.push(&d.label);
    }
    out
}

/// The address of a file of a release: the ONE function that builds a download address on the site.
/// The pages of the Storage Server and the pages of the tools (`docgen::tool_pages`) call it, so the
/// day the downloads go through another host, this is the place that changes.
pub fn release_asset_url(repo: &str, tag: &str, file: &str) -> String {
    format!("https://github.com/{repo}/releases/download/{tag}/{file}")
}

/// The address of a file of the release of the Storage Server.
pub fn url(settings: &Settings, file: &str) -> String {
    release_asset_url(&settings.repo, &settings.tag, file)
}

/// The name of the group of the download buttons of the page of the Storage Server, for a reader of a screen.
pub const DOWNLOADS_LABEL: &str = "Downloads";

/// The button of one download: the first one is the accent stone, the others raised paper.
fn button(settings: &Settings, d: &Download, primary: bool) -> String {
    let first = &d.files[0];
    format!(
        "<a class=\"btn {}\" href=\"{}\" title=\"{}\">{}</a>\n",
        if primary { "btn-primary" } else { "btn-secondary" },
        esc(&url(settings, &first.file)),
        esc(&first.name),
        esc(&d.label)
    )
}

/// The buttons, below the title of the page: one for each download, then one quiet button for each
/// of `links` (the label and the path of a page of the site). Empty when the data has no download.
pub fn buttons_html(
    settings: &Option<Settings>,
    downloads: &[Download],
    links: &[(&str, &str)],
) -> String {
    let Some(s) = settings else {
        return String::new();
    };
    if downloads.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "<link rel=\"stylesheet\" href=\"/storage-pages.css\">\n\
         <div class=\"app-actions sp-dl\" role=\"group\" aria-label=\"Downloads\">\n",
    );
    for (i, d) in downloads.iter().enumerate() {
        out.push_str(&button(s, d, i == 0));
    }
    for (label, href) in links {
        out.push_str(&format!(
            "<a class=\"btn btn-secondary\" href=\"{}\">{}</a>\n",
            esc(href),
            esc(label)
        ));
    }
    out.push_str("</div>\n");
    out
}

/// The Storage Server hero actions: the primary button (`Download Azlin Control`) and a second button that
/// links to the ISO releases page. The primary button goes to the page of the tool (`tool_href`),
/// where the visitor picks the file of the system. Its label names no system.
pub fn server_hero_buttons_html(
    settings: &Option<Settings>,
    downloads: &[Download],
    tool_href: &str,
    releases_label: &str,
    releases_href: &str,
) -> String {
    if settings.is_none() {
        return String::new();
    }
    let Some(primary) = downloads.first() else {
        return String::new();
    };
    let mut out = format!(
        "<link rel=\"stylesheet\" href=\"/storage-pages.css\">\n\
         <div class=\"app-actions sp-dl\" role=\"group\" aria-label=\"{}\">\n",
        l10n::mirror(&product_page::page_key(super::SERVER_PRODUCT, "downloads"), DOWNLOADS_LABEL)
    );
    out.push_str(&format!(
        "<a class=\"btn btn-primary\" href=\"{}\">{}</a>\n",
        esc(tool_href),
        l10n::mirror(&product_page::page_key(super::SERVER_PRODUCT, "btn-1"), &primary.label)
    ));
    out.push_str(&format!(
        "<a class=\"btn btn-secondary\" href=\"{}\">{}</a>\n",
        esc(releases_href),
        l10n::mirror(&product_page::page_key(super::SERVER_PRODUCT, "btn-2"), releases_label)
    ));
    out.push_str("</div>\n");
    out
}

/// The tile of one file: the words of its link as the heading and the name of the file under it. It is the tile of the
/// apps, from the one builder.
fn tile_of(settings: &Settings, f: &File) -> String {
    apps::card_html(None, &url(settings, &f.file), &f.name, &f.file)
}

/// The files of the docs page as the tiles of the pages of the apps, in a `docs-card-grid`: every file of the release in
/// the order of [`files`], the checksums last. A file that is not published shows "Not yet available" in place of its
/// link (the deploy of the site). A phone gets the grid of the apps: one column of tiles.
pub fn tiles_html(settings: &Settings, downloads: &[Download], extra: &[File]) -> String {
    let mut tiles = String::new();
    for f in downloads.iter().flat_map(|d| d.files.iter()).chain(extra.iter()) {
        tiles.push_str(&tile_of(settings, f));
    }
    tiles.push_str(&tile_of(settings, &settings.checksums));
    format!("<div class=\"docs-card-grid\">\n{tiles}</div>\n")
}

/// Every file name of the release the page links, the checksums file last.
pub fn files(settings: &Settings, downloads: &[Download], extra: &[File]) -> Vec<String> {
    let mut out: Vec<String> = downloads
        .iter()
        .flat_map(|d| d.files.iter())
        .chain(extra.iter())
        .map(|f| f.file.clone())
        .collect();
    out.push(settings.checksums.file.clone());
    out
}

#[cfg(test)]
#[path = "downloads_test.rs"]
mod downloads_test;
