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
    server_page(map.product(SERVER_PRODUCT).unwrap(), content, "/storage/docs")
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
fn the_content_file_has_the_two_buttons_of_the_owner_in_order() {
    let content = Content::parse(CONTENT).unwrap();
    let labels: Vec<&str> = content.download.iter().map(|d| d.label.as_str()).collect();
    assert_eq!(labels, ["Download ISO", "Download AzCtl"]);
    assert!(content.downloads.is_some());
}

#[test]
fn the_button_of_azctl_downloads_the_build_that_exists() {
    // The Linux build is the one that the release job makes today. The macOS build has never run, and a
    // button whose file is missing says "Coming soon", so the first file of the AzCtl button is the Linux one.
    let content = Content::parse(CONTENT).unwrap();
    let azctl = content.download.iter().find(|d| d.label == "Download AzCtl").unwrap();
    assert_eq!(azctl.files[0].file, "AzCtl-linux-x86_64.tar.gz");
    assert!(azctl.files.iter().any(|f| f.file == "AzCtl-macos-arm64.tar.gz"), "macOS stays listed");
}

#[test]
fn the_page_links_only_the_first_file_of_each_button_at_the_stable_tag() {
    let content = Content::parse(CONTENT).unwrap();
    let s = content.downloads.as_ref().unwrap();
    let html = page(&content);
    let links = release_links(&html, &s.repo);
    let want: Vec<String> = content.download.iter().map(|d| url(s, &d.files[0].file)).collect();
    assert_eq!(links, want, "the short page links the two files of its buttons and nothing else");
    for link in &links {
        assert!(
            link.starts_with(&format!(
                "https://github.com/{}/releases/download/{}/",
                s.repo, s.tag
            )),
            "{link}"
        );
    }
    // the stable tag names no version: the files change, the address does not
    assert!(!s.tag.chars().any(|c| c.is_ascii_digit()), "{}", s.tag);
}

#[test]
fn each_button_downloads_the_first_file_of_its_download() {
    let content = Content::parse(CONTENT).unwrap();
    let s = content.downloads.as_ref().unwrap();
    let html = page(&content);
    // the row of the buttons: the rest of the page has buttons of its own
    let from = html.find("<div class=\"app-actions sp-dl\"").unwrap();
    let row = &html[from..from + html[from..].find("</div>").unwrap()];
    assert_eq!(row.matches("class=\"btn btn-primary\"").count(), 1, "one accent stone");
    assert_eq!(
        row.matches("class=\"btn btn-secondary\"").count(),
        content.download.len(),
        "the other downloads and the button of the docs"
    );
    for d in &content.download {
        let button = format!(">{}</a>", d.label);
        assert_eq!(html.matches(&button).count(), 1, "{}", d.label);
        let at = html.find(&button).unwrap();
        let anchor = &html[html[..at].rfind("<a ").unwrap()..at];
        assert!(anchor.contains(&format!("href=\"{}\"", url(s, &d.files[0].file))), "{anchor}");
    }
}

#[test]
fn the_page_has_a_button_to_the_docs_and_no_line_of_other_downloads() {
    let content = Content::parse(CONTENT).unwrap();
    let html = page(&content);
    assert!(html.contains("<a class=\"btn btn-secondary\" href=\"/storage/docs\">Documentation</a>"), "{html}");
    assert!(!html.contains("Other downloads"));
    assert!(!html.contains("SHA-256"), "the checksums are on the docs page");
    assert!(!html.contains("sp-dl-more"));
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
