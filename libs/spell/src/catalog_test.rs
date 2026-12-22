use super::*;
use std::collections::BTreeSet;

#[test]
fn every_download_is_at_its_publisher_and_pinned() {
    for spec in CATALOG {
        for d in spec.downloads() {
            let pinned = d.url.starts_with("https://raw.githubusercontent.com/LibreOffice/dictionaries/79195b017e6d70151337856c59e7d13d311d6630/")
                || d.url.starts_with("https://github.com/en-wl/wordlist/releases/download/rel-2026.02.25/");
            assert!(pinned, "{}", d.url);
            assert!(d.pin.starts_with("33:") && d.pin.len() == 99, "{}", d.url);
            assert!(d.sha256.len() == 64 && d.sha256.bytes().all(|b| b.is_ascii_hexdigit()), "{}", d.url);
            assert!(d.bytes > 0);
        }
        for f in spec.files() {
            assert!(f.pin().starts_with("33:") && f.pin().len() == 99, "{}", f.name);
        }
    }
}

#[test]
fn every_dictionary_brings_its_licence_and_names_its_people() {
    for spec in CATALOG {
        assert!(!spec.papers.is_empty() && !spec.licence.is_empty() && !spec.authors.is_empty(), "{}", spec.id);
        assert!(spec.licence_url.starts_with("https://") && spec.home.starts_with("https://"), "{}", spec.id);
    }
    // both versions of the GPL and the notice that names them
    let names: Vec<&str> = DE_DE.papers.iter().map(|f| f.name).collect();
    assert_eq!(names, ["README_de_DE_frami.txt", "COPYING_GPLv2", "COPYING_GPLv3"]);
}

#[test]
fn no_two_things_are_mixed_up() {
    let mut pins = BTreeSet::new();
    let mut ids = BTreeSet::new();
    for spec in CATALOG {
        assert!(ids.insert(spec.id));
        assert_eq!(find(spec.id), Some(spec));
        assert!(spec.files().all(|f| pins.insert(f.pin())), "{}: a file has the pin of another", spec.id);
        let sizes = spec.files().map(|f| f.name).collect::<BTreeSet<_>>();
        assert_eq!(sizes.len(), spec.files().count(), "{}: two files with one name", spec.id);
    }
    assert_eq!(find("xx"), None);
    assert_eq!(DE_DE.total_bytes(), 19_067 + 4_356_903 + 752 + 17_992 + 35_147);
    assert_eq!(EN_US.total_bytes(), 187_271);
}
