use super::*;
use std::path::PathBuf;

fn doc_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// The `![alt](/docs-flow/group/file.svg)` pictures of a Markdown text, as (alt, group, file).
fn pictures(markdown: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let mut rest = markdown;
    while let Some(at) = rest.find("![") {
        rest = &rest[at + 2..];
        let Some(close) = rest.find("](") else { break };
        let alt = rest[..close].to_string();
        let after = &rest[close + 2..];
        let Some(end) = after.find(')') else { break };
        let src = &after[..end];
        if let Some(path) = src.strip_prefix(&format!("/{URL_DIR}/")) {
            if let Some((group, file)) = path.split_once('/') {
                out.push((alt, group.to_string(), file.to_string()));
            }
        }
        rest = after;
    }
    out
}

#[test]
fn every_diagram_a_docs_file_names_is_in_the_flow_folder_of_its_group_and_has_words() {
    let mut named = 0;
    for (dir, group) in DIRS {
        let folder = doc_dir().join(dir);
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.extension().map_or(true, |e| e != "md") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for (alt, g, file) in pictures(&text) {
                assert_eq!(&g, group, "{}: {file} belongs to /{URL_DIR}/{group}/", path.display());
                assert!(alt.split_whitespace().count() >= 3, "{}: {file} needs alt text", path.display());
                assert!(folder.join(FLOW_DIR).join(&file).is_file(), "{}: no {dir}/{FLOW_DIR}/{file}", path.display());
                named += 1;
            }
        }
    }
    assert!(named >= 5, "{named} diagrams are named");
}

#[test]
fn every_diagram_has_a_size_and_no_script_and_no_outside_address() {
    for (dir, _) in DIRS {
        let Ok(entries) = std::fs::read_dir(doc_dir().join(dir).join(FLOW_DIR)) else { continue };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            let text = std::fs::read_to_string(&path).unwrap();
            let tag = &text[text.find("<svg").expect("an svg")..];
            let tag = &tag[..tag.find('>').unwrap()];
            for attr in [" width=\"", " height=\"", " viewBox=\"", " role=\"img\""] {
                assert!(tag.contains(attr), "{}: the root tag has no{attr}", path.display());
            }
            assert!(text.contains("<title"), "{}: no title", path.display());
            for bad in ["<script", "@import", "@font-face", "url(http", "href=\"http", "xlink:href=\"http", "onload"] {
                assert!(!text.contains(bad), "{}: {bad}", path.display());
            }
        }
    }
}

#[test]
fn the_diagrams_are_copied_to_the_folder_of_the_site() {
    let site = std::env::temp_dir().join(format!("docs-flow-{}", std::process::id()));
    let project = doc_dir().parent().unwrap().to_path_buf();
    write_assets(&project, &site).unwrap();
    for (dir, group) in DIRS {
        let Ok(entries) = std::fs::read_dir(doc_dir().join(dir).join(FLOW_DIR)) else { continue };
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name();
            assert!(site.join(URL_DIR).join(group).join(&name).is_file(), "{group}: {name:?}");
        }
    }
    // a schema lies where it says that it is
    for (from, to) in SCHEMAS {
        let text = std::fs::read_to_string(site.join(to)).unwrap();
        let schema: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(schema["$id"], format!("{}/{to}", crate::docgen::SITE_ROOT), "{from}");
    }
    let _ = std::fs::remove_dir_all(&site);
}
