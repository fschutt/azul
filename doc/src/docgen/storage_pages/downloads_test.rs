use super::super::server::{Content, CONTENT};
use super::super::{server_page, SiteMap, SERVER_PRODUCT};
use super::*;

fn settings() -> Settings {
    Settings {
        repo: "owner/files".into(),
        tag: "storage-latest".into(),
        more: "Other downloads:".into(),
        checksums: File {
            name: "SHA-256 checksums".into(),
            file: "SHA256SUMS".into(),
        },
    }
}

fn download(label: &str, files: &[(&str, &str)]) -> Download {
    Download {
        label: label.into(),
        text: None,
        files: files
            .iter()
            .map(|(name, file)| File {
                name: name.to_string(),
                file: file.to_string(),
            })
            .collect(),
    }
}

/// The page of the content file, as the site builds it.
fn page(content: &Content) -> String {
    let map = SiteMap::embedded();
    server_page(map.product(SERVER_PRODUCT).unwrap(), content)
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
fn the_links_of_the_page_are_the_files_of_the_data_at_the_stable_tag() {
    let content = Content::parse(CONTENT).unwrap();
    let s = content.downloads.as_ref().unwrap();
    let html = page(&content);
    let links = release_links(&html, &s.repo);
    let mut want: Vec<String> = files(s, &content.download)
        .iter()
        .map(|f| url(s, f))
        .collect();
    want.sort();
    let mut got = links.clone();
    got.sort();
    assert_eq!(got, want, "every file is linked once and nothing else is");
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
    // the row of the buttons: the rest of the page (the newsletter form) has buttons of its own
    let from = html.find("<div class=\"app-actions sp-dl\"").unwrap();
    let row = &html[from..from + html[from..].find("</div>").unwrap()];
    assert_eq!(row.matches("class=\"btn btn-primary\"").count(), 1, "one accent stone");
    assert_eq!(row.matches("class=\"btn btn-secondary\"").count(), content.download.len() - 1);
    for d in &content.download {
        let button = format!(
            ">{}</a>",
            d.label
        );
        assert_eq!(html.matches(&button).count(), 1, "{}", d.label);
        let at = html.find(&button).unwrap();
        let anchor = &html[html[..at].rfind("<a ").unwrap()..at];
        assert!(anchor.contains(&format!("href=\"{}\"", url(s, &d.files[0].file))), "{anchor}");
        // the other files of the download are in the line below the buttons, not on a button
        for f in d.files.iter().skip(1) {
            let link = format!("<a href=\"{}\">{}</a>", url(s, &f.file), f.name);
            assert!(html.contains(&link), "{link}");
        }
    }
    assert!(html.contains("<p class=\"sp-dl-more\">Other downloads: "));
}

#[test]
fn the_json_twin_lists_the_files_the_page_links() {
    let content = Content::parse(CONTENT).unwrap();
    let s = content.downloads.as_ref().unwrap();
    let value: serde_json::Value = serde_json::from_str(&json(s, &content.download)).unwrap();
    assert_eq!(value["repo"], s.repo.as_str());
    assert_eq!(value["tag"], s.tag.as_str());
    let listed: Vec<&str> = value["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap())
        .collect();
    assert_eq!(listed, files(s, &content.download));
    assert_eq!(listed.last(), Some(&"SHA256SUMS"));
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
    assert_eq!(hero_html(&None, &[]), "");
    assert_eq!(hero_html(&Some(settings()), &[]), "");
}

#[test]
fn mistakes_in_the_data_are_named() {
    let ok = vec![download("A", &[("a", "a.iso")])];
    assert!(problems(&Some(settings()), &ok).is_empty());
    assert!(problems(&None, &ok)[0].contains("[downloads]"));
    let mut bad = settings();
    bad.repo = "no-slash".into();
    assert!(problems(&Some(bad), &ok)[0].contains("owner/name"));
    let mut bad = settings();
    bad.tag = "a/b".into();
    assert!(problems(&Some(bad), &ok)[0].contains("tag"));
    let twice = vec![download("A", &[("a", "a.iso")]), download("B", &[("b", "a.iso")])];
    assert!(problems(&Some(settings()), &twice)[0].contains("twice"));
    let same_label = vec![download("A", &[("a", "a.iso")]), download("A", &[("b", "b.iso")])];
    assert!(problems(&Some(settings()), &same_label)[0].contains("twice"));
    let path = vec![download("A", &[("a", "../a.iso")])];
    assert!(problems(&Some(settings()), &path)[0].contains("plain file name"));
    let none = vec![download("A", &[])];
    assert!(problems(&Some(settings()), &none)[0].contains("no file"));
    let as_checksums = vec![download("A", &[("a", "SHA256SUMS")])];
    assert!(problems(&Some(settings()), &as_checksums)[0].contains("twice"));
}
