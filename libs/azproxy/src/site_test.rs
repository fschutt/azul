use std::fs;

use azul_storage::testing::TempDir;

use super::*;
use crate::fixtures::{container, keyset, open, small_site, SITE};

fn decoded(dir: &TempDir) -> (Site, Decoded) {
    let keys = keyset();
    let (bytes, written) = container(&keys, SITE, 3, &small_site());
    let opened = open(bytes, &keys);
    let decoded = decode(&opened, &dir.path().join("v")).unwrap();
    let site = Site::load(&dir.path().join("v")).unwrap();
    assert_eq!(site.root, written.root);
    (site, decoded)
}

#[test]
fn a_container_decodes_into_files_and_an_index_that_loads_again() {
    let dir = TempDir::new("azproxy-site");
    let (site, decoded) = decoded(&dir);
    assert_eq!(decoded.files, 4);
    assert_eq!(decoded.bytes, (14 + 13 + 14 + 17) as u64);
    assert_eq!((site.version, site.site_id, site.files().len()), (3, SITE, 4));
    assert_eq!(site.index, ["index.html"]);
    assert_eq!(site.not_found.as_deref(), Some("404.html"));
    assert!(site.signer.is_some());
    let css = site.get("style.css").unwrap();
    assert_eq!(css.content_type.split(';').next().unwrap(), "text/css");
    assert_eq!(fs::read(site.dir().join("f").join(css.number.to_string())).unwrap(), b"body{margin:0}");
    let mut text = String::new();
    std::io::Read::read_to_string(&mut site.open(css).unwrap(), &mut text).unwrap();
    assert_eq!(text, "body{margin:0}");
}

#[test]
fn a_path_is_a_file_a_folder_with_its_index_a_redirect_or_nothing() {
    let dir = TempDir::new("azproxy-site");
    let (site, _) = decoded(&dir);
    let path_of = |found: Found<'_>| match found {
        Found::File(file) => format!("file {}", file.path),
        Found::Redirect(to) => format!("redirect {to}"),
        Found::Missing(page) => format!("missing {}", page.map_or("-", |page| page.path.as_str())),
    };
    assert_eq!(path_of(site.find("/")), "file index.html");
    assert_eq!(path_of(site.find("/docs/")), "file docs/index.html");
    assert_eq!(path_of(site.find("/docs")), "redirect /docs/");
    assert_eq!(path_of(site.find("/style.css")), "file style.css");
    assert_eq!(path_of(site.find("/docs/index.html")), "file docs/index.html");
    assert_eq!(path_of(site.find("/style.css/")), "missing 404.html");
    assert_eq!(path_of(site.find("/nope")), "missing 404.html");
    assert_eq!(path_of(site.find("//style.css")), "missing 404.html");
    assert_eq!(path_of(site.find("/../index.html")), "missing 404.html");
    assert_eq!(path_of(site.find("/INDEX.HTML")), "missing 404.html");
}

#[test]
fn a_site_without_a_404_page_says_none() {
    let dir = TempDir::new("azproxy-site");
    let keys = keyset();
    let (bytes, _) = container(&keys, SITE, 1, &[("index.html", b"x")]);
    decode(&open(bytes, &keys), &dir.path().join("v")).unwrap();
    let site = Site::load(&dir.path().join("v")).unwrap();
    assert_eq!(site.find("/missing"), Found::Missing(None));
}

#[test]
fn a_decode_replaces_a_half_made_folder() {
    let dir = TempDir::new("azproxy-site");
    let keys = keyset();
    let dest = dir.path().join("v");
    fs::create_dir_all(dest.join("f")).unwrap();
    fs::write(dest.join("f").join("99"), b"left over").unwrap();
    let (bytes, _) = container(&keys, SITE, 1, &[("index.html", b"x")]);
    decode(&open(bytes, &keys), &dest).unwrap();
    assert!(!dest.join("f").join("99").exists());
    assert_eq!(Site::load(&dest).unwrap().files().len(), 1);
}

#[test]
fn an_index_that_a_crash_cut_short_is_refused() {
    let dir = TempDir::new("azproxy-site");
    let (site, _) = decoded(&dir);
    let css = site.get("style.css").unwrap().number;
    let file = site.dir().join("f").join(css.to_string());
    fs::write(&file, b"short").unwrap();
    assert!(Site::load(site.dir()).unwrap_err().message.contains("size"));
    fs::remove_file(&file).unwrap();
    assert_eq!(Site::load(site.dir()).unwrap_err().exit, 74);
}

#[test]
fn an_index_that_is_not_what_decode_writes_is_refused() {
    let dir = TempDir::new("azproxy-site");
    let (site, _) = decoded(&dir);
    let idx = site.dir().join("site.idx");
    let good = fs::read_to_string(&idx).unwrap();
    let cases: [(&str, String); 6] = [
        ("header", good.replacen("azproxy-site 1", "azproxy-site 2", 1)),
        ("unknown line", format!("{good}extra\tline\n")),
        ("twice", good.replacen("meta\tname", "meta\troot\t00\nmeta\tname", 1)),
        ("no root", good.lines().filter(|line| !line.starts_with("meta\troot")).map(|line| format!("{line}\n")).collect()),
        ("order", good.replacen("file\t1\t", "file\t7\t", 1)),
        (
            "a flag",
            good.lines()
                .map(|line| {
                    let mut parts: Vec<&str> = line.split('\t').collect();
                    if parts[0] == "file" {
                        parts[4] = "2";
                    }
                    format!("{}\n", parts.join("\t"))
                })
                .collect(),
        ),
    ];
    for (what, text) in cases {
        fs::write(&idx, text).unwrap();
        assert_eq!(Site::load(site.dir()).unwrap_err().exit, 78, "{what}");
    }
    fs::write(&idx, good.replacen("style.css", "index.html", 1)).unwrap();
    assert!(Site::load(site.dir()).is_err(), "two files with one path");
}

#[test]
fn the_memory_of_an_index_is_a_row_for_each_file_and_the_path_twice() {
    assert_eq!(index_memory(std::iter::empty()), 0);
    assert_eq!(index_memory([(10, 9, 16)].into_iter()), ROW_MEMORY_BYTES + 20 + 9 + 16);
    assert_eq!(index_memory([(10, 9, 16), (4, 3, 2)].into_iter()), 2 * ROW_MEMORY_BYTES + 20 + 9 + 16 + 8 + 3 + 2);
    let dir = TempDir::new("azproxy-site");
    let (site, _) = decoded(&dir);
    let by_hand: u64 = site.files().iter().map(|file| ROW_MEMORY_BYTES + 2 * file.path.len() as u64 + file.content_type.len() as u64 + file.etag.len() as u64).sum();
    assert_eq!(site.memory_bytes(), by_hand);
    assert!(site.memory_bytes() >= 4 * ROW_MEMORY_BYTES);
}
