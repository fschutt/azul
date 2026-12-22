use super::*;

fn release(repo: &str, tag: &str, files: &[&str]) -> Marked {
    Marked {
        repo: repo.to_string(),
        tag: tag.to_string(),
        files: files.iter().map(|f| f.to_string()).collect(),
        pages: Vec::new(),
    }
}

fn page(path: &str, html: &str) -> (String, String) {
    (path.to_string(), html.to_string())
}

/// The version of the site in these tests.
const VERSION: &str = "9.8.7";

/// The data of the Storage Server, as the build reads it.
fn storage_settings() -> downloads::Settings {
    let content = server::Content::parse(&server::content_text()).expect("the Storage Server data");
    content.downloads.expect("[downloads]")
}

#[test]
fn the_releases_come_from_the_data_and_each_one_is_listed_once() {
    let list = known(VERSION).unwrap();
    let ids: Vec<(String, String)> = list.iter().map(|r| (r.repo.clone(), r.tag.clone())).collect();
    let settings = storage_settings();
    assert_eq!(ids[0], (settings.repo.clone(), settings.tag.clone()), "the Storage Server first, from its data file");
    for tag in ["azlin-ci-latest", "page-proxy-latest"] {
        assert!(ids.contains(&("fschutt/azul".to_string(), tag.to_string())), "{tag}: {ids:?}");
    }
    assert!(ids.iter().any(|(repo, tag)| repo == "fschutt/azul" && tag.starts_with("server-tools-")), "{ids:?}");
    assert!(ids.contains(&(RELEASE_REPO.to_string(), VERSION.to_string())), "the release of the site, with the demos: {ids:?}");
    assert_eq!(RELEASE_REPO, "fschutt/azul");
    let mut sorted = ids.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), ids.len(), "no release twice");
}

#[test]
fn the_storage_release_has_every_file_of_the_data_not_only_those_of_the_tool_page() {
    let content = server::Content::parse(&server::content_text()).unwrap();
    let settings = content.downloads.as_ref().unwrap();
    let storage = &known(VERSION).unwrap()[0];
    assert_eq!(storage.files, downloads::files(settings, &content.download, &content.extra_files));
    assert!(storage.files.iter().any(|f| f.ends_with(".iso")), "{:?}", storage.files);
    assert!(storage.files.iter().any(|f| f == "SHA256SUMS"), "{:?}", storage.files);
}

#[test]
fn two_tools_of_one_release_are_one_release_with_the_files_of_both() {
    let mut list = Vec::new();
    join(&mut list, release("o/r", "t", &["a", "SHA256SUMS"]));
    join(&mut list, release("o/r", "t", &["b", "SHA256SUMS"]));
    join(&mut list, release("o/r", "other", &["c"]));
    join(&mut list, release("p/r", "t", &["d"]));
    assert_eq!(list.len(), 3);
    assert_eq!(list[0].files, ["a", "SHA256SUMS", "b"], "joined, in order, without a repeat");
    assert_eq!((list[1].repo.as_str(), list[1].tag.as_str()), ("o/r", "other"));
    assert_eq!((list[2].repo.as_str(), list[2].tag.as_str()), ("p/r", "t"), "the repository is part of the identity");
}

#[test]
fn a_page_is_listed_when_it_holds_an_address_of_the_release_and_for_no_other_reason() {
    let r = release("o/r", "storage-latest", &["a.iso"]);
    let link = downloads::release_asset_url("o/r", "storage-latest", "a.iso");
    let pages = vec![
        page("storage/docs", &format!("<a href=\"{link}\">a.iso</a>")),
        page("storage/ctl", &format!("<a href=\"{link}\">a.iso</a><a href=\"{link}\">again</a>")),
        page("storage", "<a href=\"/storage/ctl\">Download</a>"),
        page("a", &format!("<a href=\"{}\">x</a>", downloads::release_asset_url("o/r", "storage-latest-2", "a.iso"))),
        page("b", &format!("<a href=\"{}\">x</a>", downloads::release_asset_url("other/r", "storage-latest", "a.iso"))),
        page("c", &format!("<a href=\"{}\">x</a>", downloads::release_asset_url("o/r", "other", "a.iso"))),
    ];
    assert_eq!(pages_linking(&pages, &r), ["storage/ctl", "storage/docs"], "sorted, once, and not the near misses");
    assert!(r.prefix().ends_with("/storage-latest/"), "the tag ends at the slash: {}", r.prefix());
}

#[test]
fn the_demos_of_the_release_of_the_site_are_listed_with_every_page_that_links_them() {
    use crate::dllgen::deploy::asset_url;
    let me = release(RELEASE_REPO, VERSION, &[]);
    // the address of a demo, of a phone build and of a file on Pages, as the pages of the apps build them
    let linux = asset_url(VERSION, "demos/AzMaps-linux");
    let phone = asset_url(VERSION, "mobile-apps/AzMaps-android-arm64.apk");
    let small = asset_url(VERSION, "api.json");
    assert!(linux.starts_with(&me.prefix()) && linux.ends_with("/AzMaps-linux.tar.gz"), "{linux}");
    assert!(phone.starts_with(&me.prefix()) && phone.ends_with("/AzMaps-android-arm64.apk"), "{phone}");
    assert!(!small.starts_with(&me.prefix()), "a small file is on Pages, not on the release: {small}");
    let tile = |url: &str| format!("<a class=\"docs-card\" data-os=\"linux\" href=\"{url}\"><h4>Linux x86-64</h4></a>");
    let old = asset_url("9.8.6", "demos/AzMaps-linux");
    let pages = vec![
        page("apps/maps", &tile(&linux)),
        page("apps/maps/releases", &format!("{}{}", tile(&linux), tile(&phone))),
        page("apps/paint", &tile(&old)),
        page("apps", "<a href=\"/apps/maps\">Maps</a>"),
    ];
    let list = collect(&pages, VERSION).unwrap();
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!((list[0].repo.as_str(), list[0].tag.as_str()), (RELEASE_REPO, VERSION));
    assert_eq!(list[0].pages, ["apps/maps", "apps/maps/releases"], "the pages of the apps that link this release, not the one that links an older one");
    assert_eq!(list[0].files, ["AzMaps-android-arm64.apk", "AzMaps-linux.tar.gz"], "the files the pages link");
}

#[test]
fn the_name_of_a_linked_file_ends_at_the_end_of_its_address() {
    let r = release("o/r", "t", &[]);
    let url = |f: &str| downloads::release_asset_url("o/r", "t", f);
    let html = format!(
        "<a href=\"{}\">a</a> <a href='{}'>b</a> text {} and ({}) <code>{}</code>{}",
        url("a.zip"), url("b.zip"), url("c.zip"), url("d.zip"), url("e.zip"), url("f.zip")
    );
    let pages = vec![page("p", &html)];
    assert_eq!(files_linked(&pages, &r), ["a.zip", "b.zip", "c.zip", "d.zip", "e.zip", "f.zip"]);
    assert!(files_linked(&[page("q", "<p>nothing</p>")], &r).is_empty());
}

#[test]
fn a_release_no_page_links_is_not_in_the_list() {
    let pages = vec![page("x", "<p>nothing</p>")];
    assert!(collect(&pages, VERSION).unwrap().is_empty());
}

#[test]
fn the_json_lists_each_release_with_its_files_and_its_pages() {
    let marked = vec![
        Marked {
            repo: "o/r".to_string(),
            tag: "t".to_string(),
            files: vec!["a".to_string(), "SHA256SUMS".to_string()],
            pages: vec!["storage/ctl".to_string(), "storage/docs".to_string()],
        },
        Marked { repo: "p/q".to_string(), tag: "u".to_string(), files: vec![], pages: vec!["pages/proxy".to_string()] },
    ];
    let text = json(&marked);
    assert!(text.ends_with("}\n"), "one line break at the end");
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let list = value["releases"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["repo"], "o/r");
    assert_eq!(list[0]["tag"], "t");
    assert_eq!(list[0]["files"], serde_json::json!(["a", "SHA256SUMS"]));
    assert_eq!(list[0]["pages"], serde_json::json!(["storage/ctl", "storage/docs"]));
    assert_eq!(list[1]["pages"], serde_json::json!(["pages/proxy"]));
    assert_eq!(json(&[]), "{\n  \"releases\": []\n}\n", "no release is an empty list, not a missing key");
}

#[test]
fn the_path_of_a_page_comes_from_its_file_and_the_index_twin_is_not_a_page_of_its_own() {
    let root = Path::new("/site");
    assert_eq!(page_path(root, &root.join("storage/ctl.html")), Some("storage/ctl".to_string()));
    assert_eq!(page_path(root, &root.join("storage.html")), Some("storage".to_string()));
    assert_eq!(page_path(root, &root.join("storage/ctl/index.html")), None);
    assert_eq!(page_path(root, &root.join("index.html")), None);
    assert_eq!(page_path(root, &root.join("flora.css")), None);
    assert_eq!(page_path(root, Path::new("/elsewhere/a.html")), None);
}

#[test]
fn write_puts_the_json_into_the_site_from_the_files_the_build_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let link = downloads::release_asset_url("fschutt/azul", "page-proxy-latest", "AzPageProxy-linux-x86_64.tar.gz");
    let html = format!("<a href=\"{link}\">x</a>");
    std::fs::create_dir_all(dir.path().join("pages/proxy")).unwrap();
    std::fs::write(dir.path().join("pages/proxy.html"), &html).unwrap();
    std::fs::write(dir.path().join("pages/proxy/index.html"), &html).unwrap();
    std::fs::write(dir.path().join("plain.html"), "<p>no link</p>").unwrap();
    let written = vec![
        dir.path().join("pages/proxy.html"),
        dir.path().join("pages/proxy/index.html"),
        dir.path().join("plain.html"),
    ];
    write(dir.path(), &written, VERSION).unwrap();
    let value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.path().join(FILE)).unwrap()).unwrap();
    let list = value["releases"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!(list[0]["tag"], "page-proxy-latest");
    assert_eq!(list[0]["pages"], serde_json::json!(["pages/proxy"]));
}

/// The folders of the checkout that hold no text of ours.
const SKIPPED_FOLDERS: [&str; 5] = [".git", "target", "node_modules", "third_party", "webrender"];

/// The kinds of file that can name a repository.
const TEXT_KINDS: [&str; 14] =
    ["rs", "toml", "md", "yml", "yaml", "py", "sh", "json", "html", "txt", "js", "css", "h", "swift"];

fn files_of(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            let name = entry.file_name();
            if !SKIPPED_FOLDERS.iter().any(|skip| name == *skip) {
                files_of(&path, out);
            }
        } else if path.extension().and_then(|e| e.to_str()).is_some_and(|e| TEXT_KINDS.contains(&e)) {
            out.push(path);
        }
    }
}

/// The Worker that serves the downloads reads no file of the checkout, so its settings name the repository a second time; and the guide of the
/// people who publish the server says how it was made.
const WORKER_COPIES: [&str; 3] = ["doc/workers/downloads/sources.json", "doc/workers/downloads/wrangler.toml", "iso/docs/RELEASES.md"];

/// The name of the downloads repository belongs to the data file. The settings of the downloads Worker and the guide of the publishers hold the
/// only copies, and they name the same repository: a new name that is put into the data file alone fails here.
#[test]
fn the_name_of_the_downloads_repository_is_in_the_data_file_and_the_worker_has_the_same() {
    let repo = storage_settings().repo;
    let short = repo.rsplit('/').next().unwrap().to_string();
    // a plain word as a name (`downloads`) is everywhere: then the whole `owner/name` is what we look for
    let name = if short.contains('-') && short.len() >= 12 { short } else { repo.clone() };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
    let data = root.join("doc").join("storage_pages").join("storage_server.toml");
    let mut files = Vec::new();
    files_of(&root, &mut files);
    assert!(files.len() > 1000 && files.contains(&data), "the walk found the checkout: {} files", files.len());
    let mut copies = Vec::new();
    for copy in WORKER_COPIES {
        let text = std::fs::read_to_string(root.join(copy)).unwrap_or_else(|e| panic!("{copy}: {e}"));
        assert!(text.contains(&repo), "{copy} does not name `{repo}`, the repository of doc/storage_pages/storage_server.toml");
    }
    let worker: Vec<PathBuf> = WORKER_COPIES.iter().map(|copy| root.join(copy)).collect();
    for file in files.iter().filter(|f| **f != data && !worker.contains(f)) {
        let too_big = std::fs::metadata(file).map(|m| m.len() > 2_000_000).unwrap_or(true);
        if too_big {
            continue;
        }
        if std::fs::read_to_string(file).is_ok_and(|text| text.contains(&name)) {
            copies.push(file.strip_prefix(&root).unwrap_or(file).display().to_string());
        }
    }
    assert!(
        copies.is_empty(),
        "the name `{name}` is written only in doc/storage_pages/storage_server.toml, the two files of the Worker and iso/docs/RELEASES.md; these files name it too: {copies:?}"
    );
}
