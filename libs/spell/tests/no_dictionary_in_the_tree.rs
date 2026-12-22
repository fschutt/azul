//! The published dictionaries are fetched by the person who wants one: their licences are not ours, and an installer without them is smaller. So
//! no file of one may be in the repository, from which every package, bundle and image is made. This test reads the whole tree.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use azul_spell::{build::digest_text, catalog::CATALOG};

/// Folders that hold no source: builds and the store of git.
fn is_output(name: &str) -> bool {
    name == ".git" || name == "node_modules" || name.starts_with("target")
}

fn walk(dir: &Path, f: &mut dyn FnMut(&Path, u64)) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        if kind.is_dir() {
            if !is_output(&name) {
                walk(&entry.path(), f);
            }
        } else if kind.is_file() {
            f(&entry.path(), entry.metadata().map_or(0, |m| m.len()));
        }
    }
}

/// What is wrong with the files below `root`, and how many there are.
fn findings(root: &Path) -> (Vec<String>, usize) {
    let mut pins: HashMap<u64, Vec<&str>> = HashMap::new();
    for spec in CATALOG {
        for d in spec.downloads() {
            pins.entry(d.bytes).or_default().push(d.pin);
        }
        // the licence texts may be anywhere: the GPL is a text of many projects
        for f in [&spec.aff, &spec.dic] {
            pins.entry(f.bytes()).or_default().push(f.pin());
        }
    }
    let papers: Vec<&str> = CATALOG.iter().flat_map(|s| s.papers).map(|f| f.pin()).collect();
    let fixtures = root.join("libs/spell/tests/fixtures");
    let (mut bad, mut seen) = (Vec::new(), 0);
    walk(root, &mut |path, bytes| {
        seen += 1;
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        let shown = path.strip_prefix(root).unwrap_or(path).display();
        let own = path.starts_with(&fixtures) && bytes < 20_000;
        if name.ends_with(".azspell") || ((name.ends_with(".aff") || name.ends_with(".dic")) && !name.starts_with("hyph") && !own) {
            bad.push(format!("{shown}: a dictionary"));
        }
        if let Some(pins) = pins.get(&bytes) {
            let digest = fs::read(path).map(|b| digest_text(&b)).unwrap_or_default();
            if pins.contains(&digest.as_str()) && !papers.contains(&digest.as_str()) {
                bad.push(format!("{shown}: the bytes of a published dictionary"));
            }
        }
    });
    (bad, seen)
}

#[test]
fn no_published_dictionary_is_in_the_repository() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().expect("the workspace");
    let (bad, seen) = findings(&root);
    assert!(bad.is_empty(), "{bad:#?}");
    assert!(seen > 3_000, "only {seen} files: this is not the whole tree");
}

/// The test can fail: a tree with such files is found out.
#[test]
fn a_dictionary_is_found_by_its_name() {
    let dir = azul_storage::testing::TempDir::new("spell-tree");
    let at = |p: &str| dir.path().join(p);
    for p in ["apps/x/de_DE_frami.dic", "libs/spell/tests/fixtures/de.dic", "a/en_US.AFF", "b/compiled.azspell", "target/x.dic", "c/hyph_de.dic"] {
        fs::create_dir_all(at(p).parent().expect("a folder")).expect("a folder");
        fs::write(at(p), "1\nx\n").expect("a file");
    }
    fs::write(at("libs/spell/tests/fixtures/large.dic"), vec![b'x'; 30_000]).expect("a file");
    let (mut bad, _) = findings(dir.path());
    bad.sort();
    assert_eq!(bad.len(), 4, "{bad:#?}");
}
