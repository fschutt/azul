//! The examples of the documentation are read by the reader of the packager: each block of JSON of the pages of the Page Proxy documentation.

use std::path::Path;

use crate::{jsontree::Node, sitefile, sitefill};

/// The rest of a site for an example that shows only some keys.
static REST: [&str; 3] = [
    r#"{ "format": 3, "site": { "name": "T", "hosts": ["t.test"], "kind": "static" } }"#,
    r#"{ "format": 3, "site": { "name": "T", "hosts": ["t.test"], "kind": "php" }, "run": { "runtime": { "tool": "php", "version": "8", "sha256": "sha256-c34e6e4a190fed982fdc202b6e7324b657e12f6a05414e01abb5f4d3cf3b878c" }, "command": ["php"] } }"#,
    r#"{ "format": 3, "site": { "name": "T", "hosts": ["t.test"], "kind": "app" }, "client": { "app": { "shell": "/index.html", "state": { "persist": "none" } } } }"#,
];

fn whole(example: &str) -> Result<(), String> {
    let has_format = matches!(crate::jsontree::parse(example).map_err(|error| error.what)?.node, Node::Obj(members) if members.iter().any(|member| member.key == "format"));
    if has_format {
        return sitefile::parse(example, crate::pack::AZPROXY_VERSION).map(|_| ()).map_err(|error| error.to_string());
    }
    let body = example.trim().strip_prefix('{').ok_or("no object")?;
    let example = format!("{{ \"format\": 3,{body}");
    let mut last = String::new();
    for rest in REST {
        match sitefill::fill(Some(&example), rest, crate::pack::AZPROXY_VERSION) {
            Ok(_) => return Ok(()),
            Err(error) => last = error.to_string(),
        }
    }
    Err(last)
}

#[test]
fn every_site_file_of_the_documentation_is_read() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../doc/docs_pages/pages");
    let mut read = 0;
    for entry in std::fs::read_dir(&dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display())) {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("```toml"), "{} shows a file of the old form", path.display());
        for block in text.split("```json\n").skip(1) {
            let example = block.split("```").next().unwrap();
            // The settings of the sign-in are a file of their own: the command below them reads it.
            if block.split("```").nth(2).is_some_and(|next| next.starts_with("bash\nazproxy access set ")) {
                continue;
            }
            if let Err(error) = whole(example) {
                panic!("{}: {error}\n{example}", path.display());
            }
            read += 1;
        }
    }
    assert!(read >= 5, "{read} examples");
}

#[test]
fn an_example_that_is_wrong_is_found() {
    assert!(whole("{ \"limits\": [{ \"match\": \"/a\", \"per_address\": \"5/week\" }] }").is_err());
    assert!(whole("{ \"limit\": [] }").is_err());
    assert!(whole("{ \"format\": 3 }").is_err());
    assert!(whole("{ \"pages\": [{ \"match\": \"/\", \"runs\": \"server\" }] }").is_ok(), "for a PHP site");
}
