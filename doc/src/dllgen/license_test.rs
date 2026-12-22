//! The licence that our packages name is the one of the file LICENSE.

use std::path::{Path, PathBuf};

fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    for path in entries.map(|e| e.unwrap().path()) {
        if path.is_dir() {
            files_under(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// A package manifest, or a generator that writes one.
fn names_a_licence(path: &Path) -> bool {
    let name = path.file_name().unwrap().to_string_lossy();
    let generator = name.ends_with(".rs") && path.components().any(|c| c.as_os_str() == "v2");
    generator
        || [
            "package.json",
            "composer.json",
            "shard.yml",
            "PKGBUILD",
            "pyproject.toml",
            "Cargo.toml",
        ]
        .contains(&name.as_ref())
        || [".cabal", ".asd", ".rockspec"]
            .iter()
            .any(|end| name.ends_with(end))
}

#[test]
fn every_language_package_names_the_licence_of_the_repository() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    assert!(std::fs::read_to_string(root.join("LICENSE"))
        .unwrap()
        .starts_with("MIT License"));
    let mut files = Vec::new();
    for dir in ["examples", "packaging", "doc/src/codegen/v2"] {
        files_under(&root.join(dir), &mut files);
    }
    files.retain(|path| names_a_licence(path));
    assert!(
        files.len() > 50,
        "only {} files were looked at",
        files.len()
    );
    let mut other = Vec::new();
    for path in files {
        let text = std::fs::read_to_string(&path).unwrap();
        for (number, line) in text.lines().enumerate() {
            if line.to_lowercase().contains("license")
                && (line.contains("MPL") || line.contains("Apache"))
            {
                other.push(format!(
                    "{}:{}: {}",
                    path.display(),
                    number + 1,
                    line.trim()
                ));
            }
        }
    }
    assert!(other.is_empty(), "{}", other.join("\n"));
}

#[test]
fn the_notice_says_where_the_source_of_webrender_is() {
    let notice = super::webrender_notice("1.2.3");
    assert!(
        notice.contains("WebRender") && notice.contains("MPL-2.0"),
        "{notice}"
    );
    assert!(
        notice.contains("https://github.com/fschutt/azul/tree/1.2.3/webrender"),
        "{notice}"
    );
}

/// The packages take their notice from packaging/NOTICE.txt, a release takes it from `webrender_notice`.
#[test]
fn the_notice_of_the_packages_names_the_same_source() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let notice = std::fs::read_to_string(root.join("packaging/NOTICE.txt")).unwrap();
    assert!(notice.contains("WebRender") && notice.contains("MPL-2.0"));
    assert!(notice.contains("https://github.com/fschutt/azul/tree/master/webrender"));
    let aur = std::fs::read_to_string(root.join("packaging/aur/PKGBUILD")).unwrap();
    assert!(aur.contains("cat LICENSE packaging/NOTICE.txt | install "));
    let workflow = std::fs::read_to_string(root.join(".github/workflows/rust.yml")).unwrap();
    // .deb and its sisters, the same for the other processors, npm, gem, NuGet, Maven
    assert_eq!(
        workflow
            .matches("cat LICENSE packaging/NOTICE.txt > ")
            .count(),
        6
    );
}
