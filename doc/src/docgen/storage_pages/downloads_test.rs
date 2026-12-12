use super::super::server::{Content, CONTENT};
use super::super::{server_page, SiteMap, SERVER_PRODUCT};
use super::*;

fn file(name: &str, file: &str) -> File {
    File {
        name: name.into(),
        file: file.into(),
        about: format!("About {file}."),
    }
}

fn settings() -> Settings {
    Settings {
        repo: "owner/files".into(),
        tag: "storage-latest".into(),
        checksums: file("SHA-256 checksums", "SHA256SUMS"),
    }
}

fn download(label: &str, files: &[(&str, &str)]) -> Download {
    Download {
        label: label.into(),
        files: files.iter().map(|(name, f)| file(name, f)).collect(),
    }
}

/// The page of the content file, as the site builds it.
fn page(content: &Content) -> String {
    let map = SiteMap::embedded();
    server_page(map.product(SERVER_PRODUCT).unwrap(), content, "/storage/releases")
}

/// Every `href` of the page that points into the repository of the files, in the order of the page.
fn release_links(html: &str, repo: &str) -> Vec<String> {
    let start = format!("href=\"https://github.com/{repo}/");
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find(&start) {
        let from = i + "href=\"".len();
        let len = rest[from..].find('"').unwrap();
        out.push(rest[from..from + len].to_string());
        rest = &rest[from + len..];
    }
    out
}

#[test]
fn the_content_file_has_azctl_first_and_iso_second() {
    let content = Content::parse(CONTENT).unwrap();
    let labels: Vec<&str> = content.download.iter().map(|d| d.label.as_str()).collect();
    assert_eq!(labels, ["Download Azlin Control", "Download ISO"]);
    assert!(content.downloads.is_some());
}

#[test]
fn the_download_of_azctl_lists_a_file_for_every_system_and_the_page_has_no_system_script() {
    let content = Content::parse(CONTENT).unwrap();
    let azctl = content.download.iter().find(|d| d.label == "Download Azlin Control").unwrap();
    assert_eq!(azctl.files[0].file, "AzCtl-linux-x86_64.tar.gz");
    for file in [
        "AzCtl-macos-arm64.tar.gz",
        "AzCtl-macos-x86_64.tar.gz",
        "AzCtl-windows-x86_64.zip",
        "AzCtl-android-arm64.apk",
    ] {
        assert!(azctl.files.iter().any(|f| f.file == file), "{file}");
    }
    // the platform choice is on the page of the tool: this page has no script that picks a system
    let html = page(&content);
    let hero = &html[html.find("<section class=\"hero\"").expect("the hero")..];
    let hero = &hero[..hero.find("</section>").unwrap()];
    assert!(!hero.contains("<script"), "no script in the hero: {hero}");
    assert!(!html.contains("navigator.userAgent") && !html.contains("navigator.platform"), "no system detection: {html}");
}

#[test]
fn the_page_links_no_file_of_the_release_the_button_leads_to_the_tool_page() {
    let content = Content::parse(CONTENT).unwrap();
    let s = content.downloads.as_ref().unwrap();
    let html = page(&content);
    assert!(release_links(&html, &s.repo).is_empty(), "the files are listed on /storage/ctl");
    assert!(!s.tag.chars().any(|c| c.is_ascii_digit()), "{}", s.tag);
}

#[test]
fn the_hero_has_download_azctl_primary_to_the_tool_page_and_iso_releases_secondary_and_no_docs_button() {
    let content = Content::parse(CONTENT).unwrap();
    let html = page(&content);
    let from = html.find("<div class=\"app-actions sp-dl\"").unwrap();
    let row = &html[from..from + html[from..].find("</div>").unwrap()];
    assert_eq!(row.matches("class=\"btn btn-primary\"").count(), 1, "one accent stone");
    assert_eq!(row.matches("class=\"btn btn-secondary\"").count(), 1, "one secondary button (ISO Releases)");
    assert!(row.contains("<a class=\"btn btn-primary\" href=\"/storage/ctl\">Download Azlin Control</a>"), "{row}");
    assert!(!row.contains(" for "), "the label names no system: {row}");
    assert!(row.contains("<a class=\"btn btn-secondary\" href=\"/storage/releases\">ISO Releases</a>"), "{row}");
    assert!(!row.contains("Documentation"), "Documentation moved to /storage/releases: {row}");
    assert!(!html.contains("Other downloads"));
    assert!(!html.contains("SHA-256"), "the checksums are on the releases/docs page");
    assert!(!html.contains("sp-dl-more"));
}

#[test]
fn one_function_builds_the_address_of_a_file_of_a_release() {
    assert_eq!(
        release_asset_url("owner/files", "storage-latest", "AzCtl-linux-x86_64.tar.gz"),
        "https://github.com/owner/files/releases/download/storage-latest/AzCtl-linux-x86_64.tar.gz"
    );
    let s = settings();
    assert_eq!(url(&s, "a.zip"), release_asset_url(&s.repo, &s.tag, "a.zip"));
}

#[test]
fn the_tiles_list_every_file_in_order_with_its_link_its_name_and_its_words() {
    let s = settings();
    let downloads = vec![
        download("Download ISO", &[("ISO", "a.iso")]),
        download("Download App", &[("App", "app.tar.gz"), ("App for another system", "other.tar.gz")]),
    ];
    let extra = vec![file("Notes", "notes.txt")];
    let tiles = tiles_html(&s, &downloads, &extra);
    let order = ["a.iso", "app.tar.gz", "other.tar.gz", "notes.txt", "SHA256SUMS"];
    let names = ["ISO", "App", "App for another system", "Notes", "SHA-256 checksums"];
    let mut at = 0;
    for (file, name) in order.iter().zip(names) {
        // the tile of the apps: the heading, the name of the file, and the words that say what it is
        let tile = format!(
            "<a class=\"docs-card\" href=\"{}\"><h4>{name}</h4><p class=\"docs-card-file\">{file}</p><p class=\"docs-card-about\">About {file}.</p></a>\n",
            url(&s, file)
        );
        let found = tiles[at..].find(&tile).unwrap_or_else(|| panic!("{file} is missing or out of order: {tiles}"));
        at += found + tile.len();
    }
    assert_eq!(tiles.matches("<a class=\"docs-card\"").count(), order.len());
    // one grid of the apps, no table, and no system: a file that is no build for a system is never moved by the script of the apps
    assert!(tiles.starts_with("<div class=\"docs-card-grid\">\n") && tiles.ends_with("</div>\n"));
    for gone in ["<table", "<tr", "data-os", "<script"] {
        assert!(!tiles.contains(gone), "`{gone}` in the tiles: {tiles}");
    }
}

#[test]
fn the_tile_of_a_file_is_the_tile_of_the_apps_made_by_the_one_builder() {
    use crate::docgen::apps::{card_html, tile_html};
    // the tile of a platform build is the one builder with a system and no second line
    assert_eq!(
        tile_html("linux", "https://x/f.tgz", "Linux x86-64", "f.tgz"),
        card_html(Some("linux"), "https://x/f.tgz", "Linux x86-64", "f.tgz", "")
    );
    assert_eq!(
        tile_html("linux", "https://x/f.tgz", "Linux x86-64", "f.tgz"),
        "<a class=\"docs-card\" data-os=\"linux\" href=\"https://x/f.tgz\"><h4>Linux x86-64</h4><p class=\"docs-card-file\">f.tgz</p></a>\n"
    );
    // a file of the Storage Server is the same tile without the system, and with its words when it has them
    let s = settings();
    let mut one = file("ISO", "a.iso");
    assert_eq!(tile_of(&s, &one), card_html(None, &url(&s, "a.iso"), "ISO", "a.iso", "About a.iso."));
    one.about.clear();
    assert!(!tile_of(&s, &one).contains("docs-card-about"), "no words, no line");
    // what the file says is text, never markup
    one.about = "a <b> & c".into();
    assert!(tile_of(&s, &one).contains("<p class=\"docs-card-about\">a &lt;b&gt; &amp; c</p>"));
}

/// The exact shape of an anchor. scripts/test_prune_dead_release_links.py holds the same text: the deploy
/// reads it with a regular expression, and rewrites it into a disabled button.
#[test]
fn a_button_is_the_anchor_the_prune_script_reads() {
    let s = settings();
    let d = download("Download ISO", &[("Storage Server ISO for x86-64", "StorageServer-x86_64.iso")]);
    assert_eq!(
        button(&s, &d, true),
        "<a class=\"btn btn-primary\" href=\"https://github.com/owner/files/releases/download/storage-latest/StorageServer-x86_64.iso\" title=\"Storage Server ISO for x86-64\">Download ISO</a>\n"
    );
    assert_eq!(
        button(&s, &d, false),
        "<a class=\"btn btn-secondary\" href=\"https://github.com/owner/files/releases/download/storage-latest/StorageServer-x86_64.iso\" title=\"Storage Server ISO for x86-64\">Download ISO</a>\n"
    );
}

#[test]
fn a_page_without_downloads_has_no_buttons() {
    assert_eq!(buttons_html(&None, &[], &[]), "");
    assert_eq!(buttons_html(&Some(settings()), &[], &[("Docs", "/storage/docs")]), "");
}

#[test]
fn mistakes_in_the_data_are_named() {
    let ok = vec![download("A", &[("a", "a.iso")])];
    assert!(problems(&Some(settings()), &ok, &[]).is_empty());
    assert!(problems(&None, &ok, &[])[0].contains("[downloads]"));
    let mut bad = settings();
    bad.repo = "no-slash".into();
    assert!(problems(&Some(bad), &ok, &[])[0].contains("owner/name"));
    let mut bad = settings();
    bad.tag = "a/b".into();
    assert!(problems(&Some(bad), &ok, &[])[0].contains("tag"));
    let twice = vec![download("A", &[("a", "a.iso")]), download("B", &[("b", "a.iso")])];
    assert!(problems(&Some(settings()), &twice, &[])[0].contains("twice"));
    let same_label = vec![download("A", &[("a", "a.iso")]), download("A", &[("b", "b.iso")])];
    assert!(problems(&Some(settings()), &same_label, &[])[0].contains("twice"));
    let path = vec![download("A", &[("a", "../a.iso")])];
    assert!(problems(&Some(settings()), &path, &[])[0].contains("plain file name"));
    let none = vec![download("A", &[])];
    assert!(problems(&Some(settings()), &none, &[])[0].contains("no file"));
    let as_checksums = vec![download("A", &[("a", "SHA256SUMS")])];
    assert!(problems(&Some(settings()), &as_checksums, &[])[0].contains("twice"));
}

#[test]
fn a_file_may_have_no_second_line_but_never_one_that_repeats_its_name_and_an_extra_file_is_checked_like_the_others() {
    // no words: the name says it
    let mut mute = download("A", &[("a", "a.iso")]);
    mute.files[0].about.clear();
    assert!(problems(&Some(settings()), &[mute], &[]).is_empty());
    // words that say the name again: the tile would say it twice
    let mut again = download("A", &[("AzCtl for Linux", "a.tgz")]);
    again.files[0].about = "AzCtl for Linux on x86-64.".into();
    let found = problems(&Some(settings()), &[again], &[]);
    assert!(found[0].contains("repeat `azctl`") && found[0].contains("a.tgz"), "{found:?}");
    assert_eq!(repeated_word("Kernel configuration of the ISO", "The configuration it was built with."), Some("configuration".into()));
    assert_eq!(repeated_word("SHA-256 checksums", "The SHA-256 of every other file."), None, "words of three letters do not count");
    assert_eq!(repeated_word("Inputs of the ISO", "THE ISO IS FREE SOFTWARE"), None);
    let ok = vec![download("A", &[("a", "a.iso")])];
    let dup = vec![file("again", "a.iso")];
    assert!(problems(&Some(settings()), &ok, &dup)[0].contains("twice"));
    let bad = vec![file("bad", "../x")];
    assert!(problems(&Some(settings()), &ok, &bad)[0].contains("plain file name"));
    assert!(problems(&None, &[], &dup)[0].contains("[downloads]"), "extra files need the table too");
}
