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
    assert_eq!(labels, ["Download Control Plane", "Download ISO"]);
    assert!(content.downloads.is_some());
}

#[test]
fn the_download_of_azctl_lists_a_file_for_every_system_and_the_page_has_no_system_script() {
    let content = Content::parse(CONTENT).unwrap();
    let azctl = content.download.iter().find(|d| d.label == "Download Control Plane").unwrap();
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
    assert!(row.contains("<a class=\"btn btn-primary\" href=\"/storage/ctl\">Download Control Plane</a>"), "{row}");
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
fn the_json_twin_lists_the_files_the_pages_link() {
    let content = Content::parse(CONTENT).unwrap();
    let s = content.downloads.as_ref().unwrap();
    let value: serde_json::Value =
        serde_json::from_str(&json(s, &content.download, &content.extra_files)).unwrap();
    assert_eq!(value["repo"], s.repo.as_str());
    assert_eq!(value["tag"], s.tag.as_str());
    let listed: Vec<&str> = value["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap())
        .collect();
    assert_eq!(listed, files(s, &content.download, &content.extra_files));
    assert_eq!(listed.last(), Some(&"SHA256SUMS"));
    for extra in &content.extra_files {
        assert!(listed.contains(&extra.file.as_str()), "{}", extra.file);
    }
}

#[test]
fn the_table_lists_every_file_with_its_link_and_its_words() {
    let s = settings();
    let downloads = vec![
        download("Download ISO", &[("ISO", "a.iso")]),
        download("Download App", &[("App", "app.tar.gz"), ("App for another system", "other.tar.gz")]),
    ];
    let extra = vec![file("Notes", "notes.txt")];
    let table = table_html(&s, &downloads, &extra);
    let order = ["a.iso", "app.tar.gz", "other.tar.gz", "notes.txt", "SHA256SUMS"];
    let mut at = 0;
    for name in order {
        let link = format!("<td><a href=\"{}\">{name}</a></td><td>About {name}.</td>", url(&s, name));
        let found = table[at..].find(&link).unwrap_or_else(|| panic!("{name} is missing or out of order: {table}"));
        at += found + link.len();
    }
    assert_eq!(table.matches("<tr><td>").count(), order.len());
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
fn every_file_says_what_it_is_and_an_extra_file_is_checked_like_the_others() {
    let mut mute = download("A", &[("a", "a.iso")]);
    mute.files[0].about = " ".into();
    assert!(problems(&Some(settings()), &[mute], &[])[0].contains("what it is"));
    let ok = vec![download("A", &[("a", "a.iso")])];
    let dup = vec![file("again", "a.iso")];
    assert!(problems(&Some(settings()), &ok, &dup)[0].contains("twice"));
    let bad = vec![file("bad", "../x")];
    assert!(problems(&Some(settings()), &ok, &bad)[0].contains("plain file name"));
    assert!(problems(&None, &[], &dup)[0].contains("[downloads]"), "extra files need the table too");
}
