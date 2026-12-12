use super::*;

fn release(repo: &str, tag: &str, files: &[&str]) -> Release {
    Release {
        repo: repo.to_string(),
        tag: tag.to_string(),
        checksums: "SHA256SUMS".to_string(),
        files: files.iter().map(|f| f.to_string()).collect(),
    }
}

fn page(path: &str, html: &str) -> (String, String) {
    (path.to_string(), html.to_string())
}

/// The data of the Storage Server, as the build reads it.
fn storage_settings() -> downloads::Settings {
    let content = server::Content::parse(&server::content_text()).expect("the Storage Server data");
    content.downloads.expect("[downloads]")
}

#[test]
fn the_releases_come_from_the_data_and_each_one_is_listed_once() {
    let list = known().unwrap();
    let ids: Vec<(String, String)> = list.iter().map(|r| (r.repo.clone(), r.tag.clone())).collect();
    let settings = storage_settings();
    assert_eq!(ids[0], (settings.repo.clone(), settings.tag.clone()), "the Storage Server first, from its data file");
    for tag in ["azlin-ci-latest", "page-proxy-latest"] {
        assert!(ids.contains(&("fschutt/azul".to_string(), tag.to_string())), "{tag}: {ids:?}");
    }
    assert!(ids.iter().any(|(repo, tag)| repo == "fschutt/azul" && tag.starts_with("server-tools-")), "{ids:?}");
    let mut sorted = ids.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), ids.len(), "no release twice");
}

#[test]
fn the_storage_release_has_every_file_of_the_data_not_only_those_of_the_tool_page() {
    let content = server::Content::parse(&server::content_text()).unwrap();
    let settings = content.downloads.as_ref().unwrap();
    let storage = &known().unwrap()[0];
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
    assert!(prefix(&r).ends_with("/storage-latest/"), "the tag ends at the slash: {}", prefix(&r));
}

#[test]
fn a_release_no_page_links_is_not_in_the_list() {
    let pages = vec![page("x", "<p>nothing</p>")];
    assert!(collect(&pages).unwrap().is_empty());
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
    write(dir.path(), &written).unwrap();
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

/// The name of the downloads repository belongs to the data file. The owner has not chosen it, so it changes in one line.
#[test]
fn the_name_of_the_downloads_repository_is_in_the_data_file_and_in_no_other_file() {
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
    for file in files.iter().filter(|f| **f != data) {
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
        "the name `{name}` is written only in doc/storage_pages/storage_server.toml; these files name it too: {copies:?}"
    );
}
