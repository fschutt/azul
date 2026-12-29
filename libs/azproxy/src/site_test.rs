use std::fs;

use azul_storage::testing::TempDir;

use super::*;
use crate::fixtures::{container, container_with, keyset, open, small_site, SITE};

fn decoded(dir: &TempDir) -> (Site, Decoded) {
    let keys = keyset();
    let (bytes, written) = container(&keys, SITE, 3, &small_site());
    let opened = open(bytes, &keys);
    let decoded = crate::fixtures::decode(&opened, &dir.path().join("v")).unwrap();
    let site = Site::load(&dir.path().join("v")).unwrap();
    assert_eq!(site.root, written.root);
    assert_eq!(site.signer, Some(written.publisher));
    (site, decoded)
}

/// A folder of the form of the first version, written by hand: an index and two files.
fn first_form(dir: &TempDir) -> (std::path::PathBuf, String) {
    let folder = dir.path().join("old");
    fs::create_dir_all(folder.join("f")).unwrap();
    let files: [(&str, &[u8], &str); 2] = [("index.html", b"<h1>front</h1>", "text/html; charset=utf-8"), ("style.css", b"body{margin:0}", "text/css; charset=utf-8")];
    let mut index = format!("azproxy-site 1\nmeta\troot\t{}\nmeta\tversion\t3\nmeta\tsite_id\t{}\nmeta\tsigner\t-\nmeta\tname\tOld site\nmeta\tnot_found\t404.html\nindex\tindex.html\n", "ab".repeat(32), "a1".repeat(16));
    for (number, (path, bytes, content_type)) in files.iter().enumerate() {
        fs::write(folder.join("f").join(number.to_string()), bytes).unwrap();
        index.push_str(&format!("file\t{number}\t{}\ttag{number}\t0\t{content_type}\t{path}\n", bytes.len()));
    }
    fs::write(folder.join("site.idx"), &index).unwrap();
    (folder, index)
}

#[test]
fn a_file_decodes_into_files_and_a_table_that_loads_again() {
    let dir = TempDir::new("azproxy-site");
    let (site, decoded) = decoded(&dir);
    assert_eq!(decoded.files, 4);
    assert_eq!(decoded.bytes, (14 + 13 + 14 + 17) as u64);
    assert_eq!((site.version, site.site_id, site.files().len()), (3, SITE, 4));
    assert_eq!(site.index, ["index.html"]);
    assert_eq!(site.not_found.as_deref(), Some("404.html"));
    assert_eq!(site.name, "Test site");
    assert!(site.meta.is_some(), "the version keeps what its sdt.toml says");
    let css = site.get("style.css").unwrap();
    assert_eq!(css.content_type.split(';').next().unwrap(), "text/css");
    assert_eq!(fs::read(site.dir().join("f").join(css.number.to_string())).unwrap(), b"body{margin:0}");
    assert_eq!((css.br, css.gzip), (None, None));
    let mut text = String::new();
    std::io::Read::read_to_string(&mut site.open(css).unwrap(), &mut text).unwrap();
    assert_eq!(text, "body{margin:0}");
    let marker = fs::read_to_string(site.dir().join(COMPLETE_FILE)).unwrap();
    assert_eq!(marker.trim(), hex(&site.root), "the marker that is written last names the build");
}

#[test]
fn the_tag_of_a_file_is_the_start_of_its_digest_and_changes_with_the_bytes() {
    let dir = TempDir::new("azproxy-site");
    let (site, _) = decoded(&dir);
    let tags: Vec<&str> = site.files().iter().map(|file| file.etag.as_str()).collect();
    assert!(tags.iter().all(|tag| tag.len() == 22 && !tag.contains('=')), "{tags:?}");
    let keys = keyset();
    let (bytes, _) = container(&keys, SITE, 4, &[("index.html", b"<h1>front</h1>"), ("style.css", b"body{margin:1}")]);
    crate::fixtures::decode(&open(bytes, &keys), &dir.path().join("w")).unwrap();
    let other = Site::load(&dir.path().join("w")).unwrap();
    assert_eq!(site.get("index.html").unwrap().etag, other.get("index.html").unwrap().etag, "the same bytes have the same tag in every version");
    assert_ne!(site.get("style.css").unwrap().etag, other.get("style.css").unwrap().etag);
}

#[test]
fn the_types_of_sdt_toml_decide_the_type_of_a_file() {
    let dir = TempDir::new("azproxy-site");
    let keys = keyset();
    let text = crate::fixtures::authored("\n[types]\ndat = \"application/x-dat\"\ncss = \"text/x-special\"\n");
    let (bytes, _) = container_with(&keys, &text, SITE, 1, &[("index.html", b"x"), ("a.dat", b"\0asm"), ("b.css", b"y"), ("c.json", b"{}")]);
    crate::fixtures::decode(&open(bytes, &keys), &dir.path().join("v")).unwrap();
    let site = Site::load(&dir.path().join("v")).unwrap();
    assert_eq!(site.get("a.dat").unwrap().content_type, "application/x-dat");
    assert_eq!(site.get("b.css").unwrap().content_type, "text/x-special");
    assert!(site.get("c.json").unwrap().content_type.starts_with("application/json"));
}

#[test]
fn the_br_and_gzip_copies_of_a_file_are_kept_and_found_by_their_size() {
    let dir = TempDir::new("azproxy-site");
    let keys = keyset();
    let (bytes, _) = container(&keys, SITE, 1, &[("index.html", b"<h1>front</h1>"), ("variants/br/index.html", b"BR-COPY"), ("variants/gzip/index.html", b"GZIP-COPY-X")]);
    crate::fixtures::decode(&open(bytes, &keys), &dir.path().join("v")).unwrap();
    let site = Site::load(&dir.path().join("v")).unwrap();
    let page = site.get("index.html").unwrap();
    assert_eq!((page.br, page.gzip), (Some(7), Some(11)));
    let mut text = String::new();
    std::io::Read::read_to_string(&mut site.open_copy(page, Encoding::Gzip).unwrap(), &mut text).unwrap();
    assert_eq!(text, "GZIP-COPY-X");
    assert_eq!((Encoding::Br.word(), Encoding::Gzip.word()), ("br", "gzip"));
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
    crate::fixtures::decode(&open(bytes, &keys), &dir.path().join("v")).unwrap();
    let site = Site::load(&dir.path().join("v")).unwrap();
    assert_eq!(site.find("/missing"), Found::Missing(None));
}

/// A site of the template `name` whose folder holds `files`, each with its own name as its text.
fn of_template(dir: &TempDir, name: &str, files: &[&str]) -> Site {
    let written = azlin_sdt::templates::render(azlin_sdt::templates::find(name).unwrap(), "docs", None);
    let (_, text) = written.iter().find(|(path, _)| path == azlin_sdt::sitefile::FILE).unwrap();
    let signed = azlin_sdt::sitefile::parse(text, azlin_sdt::pack::AZPROXY_VERSION).unwrap().signed;
    let keys = keyset();
    let files: Vec<(&str, &[u8])> = files.iter().map(|file| (*file, file.as_bytes())).collect();
    let (bytes, _) = container_with(&keys, &signed, SITE, 1, &files);
    let dest = dir.path().join(name);
    crate::fixtures::decode(&open(bytes, &keys), &dest).unwrap();
    Site::load(&dest).unwrap()
}

fn answer(site: &Site, path: &str) -> String {
    match site.route(path, None) {
        Route::File { file, status } => format!("{status} {}", file.path),
        Route::Redirect { to, status } => format!("{status} to {to}"),
        Route::Folder(to) => format!("301 to {to}"),
        Route::MissingFile(page) => format!("no file, {}", page.map_or("-", |page| page.path.as_str())),
        Route::Missing => "404 -".to_string(),
        Route::Denied(_) => "403".to_string(),
    }
}

#[test]
fn the_templates_of_next_and_svelte_answer_a_page_without_its_ending_and_the_404_page_for_the_rest() {
    for name in ["next", "svelte"] {
        let dir = TempDir::new("azproxy-site");
        let site = of_template(&dir, name, &["index.html", "404.html", "about.html", "docs.html", "docs/start.html"]);
        assert_eq!(answer(&site, "/"), "200 index.html", "{name}");
        assert_eq!(answer(&site, "/about"), "200 about.html", "{name}");
        assert_eq!(answer(&site, "/docs"), "200 docs.html", "{name}: the page wins over the folder of the same name, which has no index");
        assert_eq!(answer(&site, "/docs/start"), "200 docs/start.html", "{name}");
        assert_eq!(answer(&site, "/gone"), "404 404.html", "{name}");
        assert_eq!(answer(&site, "/app.js"), "no file, 404.html", "{name}");
    }
}

#[test]
fn the_templates_of_single_page_apps_answer_their_page_for_pages_and_never_for_files() {
    let builds: [(&str, &[&str], &str, &str); 6] = [
        ("spa", &["index.html"], "200 index.html", "200 index.html"),
        ("remix", &["index.html"], "200 index.html", "200 index.html"),
        ("remix", &["index.html", "__spa-fallback.html"], "200 index.html", "200 __spa-fallback.html"),
        ("angular", &["index.html"], "200 index.html", "200 index.html"),
        ("angular", &["index.html", "index.csr.html"], "200 index.html", "200 index.csr.html"),
        ("angular", &["index.csr.html"], "200 index.csr.html", "200 index.csr.html"),
    ];
    for (name, files, front, inner) in builds {
        let dir = TempDir::new("azproxy-site");
        let site = of_template(&dir, name, files);
        assert_eq!(answer(&site, "/"), front, "{name} {files:?}");
        for page in ["/users/7", "/users/jane.doe", "/assets/42"] {
            assert_eq!(answer(&site, page), inner, "{name} {files:?} {page}");
        }
        // With a hash in the name or without one.
        for file in ["/assets/gone-Xy12Zq89.js", "/assets/gone.js", "/main.css", "/robots.txt", "/logo.png"] {
            assert_eq!(answer(&site, file), "no file, -", "{name} {files:?} {file}");
        }
        // The rule for the files of the folder says a year, and it is no rule for a page that answers in their place.
        let page = site.resolve("/").unwrap();
        assert_eq!(site.dress(page, "/assets/42").cache_control, REVALIDATE, "{name} {files:?}");
        assert_eq!(site.dress(page, "/assets/gone.js").cache_control, REVALIDATE, "{name} {files:?}");
    }
}

#[test]
fn an_app_gets_what_is_not_in_its_folder_of_files() {
    let dir = TempDir::new("azproxy-site");
    let run = r#""run": { "runtime": { "tool": "node-quickjs", "version": "0.2.5", "sha256": "sha256-812c1d8078e47291e1f024588d818aed4fedeaa3b8db03e411b5ea3a540ab124" }, "command": ["node", "/app/server/index.mjs"], "workdir": "/app", "env": { "PORT": "${PORT}" }, "mounts": [{ "guest": "/app", "from": "tree" }] }"#;
    let text = format!(
        r#"{{ "format": 3, "site": {{ "name": "N", "hosts": ["n.example.org"], "kind": "wasix" }}, {run},
        "routes": {{ "static": [{{ "prefix": "/", "from": "folder:public" }}], "not_found": "/public/404.html" }},
        "cache": [{{ "match": "/_nuxt/*", "ttl": "1y", "immutable": true }}], "optimize": {{ "hashed_names": ["/_nuxt/*"] }} }}"#
    );
    let signed = azlin_sdt::sitefile::parse(&text, azlin_sdt::pack::AZPROXY_VERSION).unwrap().signed;
    let names = ["server/index.mjs", "public/_nuxt/a.js", "public/about/index.html", "public/404.html", "public/upload.php", "docs/index.html"];
    let files: Vec<(&str, &[u8])> = names.iter().map(|name| (*name, name.as_bytes())).collect();
    let keys = keyset();
    let (bytes, _) = container_with(&keys, &signed, SITE, 1, &files);
    crate::fixtures::decode(&open(bytes, &keys), &dir.path().join("v")).unwrap();
    let site = Site::load(&dir.path().join("v")).unwrap();
    // What the proxy answers itself; everything else goes to the app.
    let given = |path: &str| match site.route(path, None) {
        Route::File { file, .. } | Route::MissingFile(Some(file)) if site.gives(path, file) => answer(&site, path),
        Route::Redirect { to, .. } | Route::Folder(to) => format!("to {to}"),
        Route::File { .. } | Route::MissingFile(_) | Route::Missing => "app".to_string(),
        Route::Denied(_) => "403".to_string(),
    };
    assert_eq!(given("/_nuxt/a.js"), "200 public/_nuxt/a.js");
    assert_eq!((given("/about"), given("/about/")), ("to /about/".to_string(), "200 public/about/index.html".to_string()));
    for path in ["/", "/api/x", "/_nuxt/gone.js", "/public/_nuxt/a.js", "/server/index.mjs", "/upload.php", "/public/404.html", "/docs", "/docs/"] {
        assert_eq!(given(path), "app", "{path}");
    }
    let script = site.at("_nuxt/a.js").unwrap();
    assert_eq!(site.address(script), "/_nuxt/a.js");
    assert_eq!(site.dress(script, "/_nuxt/a.js").cache_control, IMMUTABLE, "the rules speak of addresses");
}

#[test]
fn a_decode_replaces_a_half_made_folder() {
    let dir = TempDir::new("azproxy-site");
    let keys = keyset();
    let dest = dir.path().join("v");
    fs::create_dir_all(dest.join("f")).unwrap();
    fs::write(dest.join("f").join("99"), b"left over").unwrap();
    let (bytes, _) = container(&keys, SITE, 1, &[("index.html", b"x")]);
    crate::fixtures::decode(&open(bytes, &keys), &dest).unwrap();
    assert!(!dest.join("f").join("99").exists());
    assert_eq!(Site::load(&dest).unwrap().files().len(), 1);
}

#[test]
fn a_decode_that_met_a_changed_entry_refuses_and_writes_no_marker() {
    let dir = TempDir::new("azproxy-site");
    let keys = keyset();
    let (mut bytes, _) = container(&keys, SITE, 1, &[("index.html", b"<h1>front</h1>")]);
    let at = bytes.windows(14).position(|window| window == b"<h1>front</h1>").unwrap();
    bytes[at + 4] = b'X';
    let opened = open(bytes, &keys);
    let dest = dir.path().join("v");
    let failure = crate::fixtures::decode(&opened, &dest).unwrap_err();
    assert_eq!(failure.exit, 2, "{}", failure.message);
    assert!(!dest.join(COMPLETE_FILE).exists(), "a version that was not finished has no marker");
    assert!(Site::load(&dest).is_err());
}

#[test]
fn a_version_that_a_crash_cut_short_or_the_disk_changed_is_refused() {
    let dir = TempDir::new("azproxy-site");
    let (site, _) = decoded(&dir);
    let css = site.get("style.css").unwrap().number;
    let file = site.dir().join("f").join(css.to_string());
    // The same size and other bytes: the digest of [files] is what tells.
    fs::write(&file, b"body{margin:9}").unwrap();
    let failure = Site::load(site.dir()).unwrap_err();
    assert_eq!(failure.exit, 78);
    assert!(failure.message.contains("not the bytes that were signed"), "{}", failure.message);
    fs::write(&file, b"short").unwrap();
    assert!(Site::load(site.dir()).unwrap_err().message.contains("not the bytes that were signed"));
    fs::remove_file(&file).unwrap();
    assert_eq!(Site::load(site.dir()).unwrap_err().exit, 74);
}

#[test]
fn a_copy_that_the_disk_changed_is_refused_as_a_file_is() {
    let dir = TempDir::new("azproxy-site");
    let keys = keyset();
    let (bytes, _) = container(&keys, SITE, 1, &[("index.html", b"<h1>front</h1>"), ("variants/br/index.html", b"BR-COPY")]);
    crate::fixtures::decode(&open(bytes, &keys), &dir.path().join("v")).unwrap();
    let copy = dir.path().join("v").join("v").join("br").join("0");
    fs::write(&copy, b"BR-COPX").unwrap();
    assert!(Site::load(&dir.path().join("v")).unwrap_err().message.contains("not the bytes that were signed"));
}

#[test]
fn a_marker_that_is_missing_or_names_another_build_refuses_the_version() {
    let dir = TempDir::new("azproxy-site");
    let (site, _) = decoded(&dir);
    let marker = site.dir().join(COMPLETE_FILE);
    fs::write(&marker, format!("{}\n", "00".repeat(32))).unwrap();
    let failure = Site::load(site.dir()).unwrap_err();
    assert_eq!(failure.exit, 78);
    assert!(failure.message.contains("marker"), "{}", failure.message);
    fs::remove_file(&marker).unwrap();
    assert!(Site::load(site.dir()).is_err(), "a folder without the marker is read as the first form and has no index");
}

#[test]
fn a_changed_sdt_toml_is_not_the_build_the_marker_names() {
    let dir = TempDir::new("azproxy-site");
    let (site, _) = decoded(&dir);
    let toml = site.dir().join(META_FILE);
    let text = fs::read_to_string(&toml).unwrap();
    fs::write(&toml, text.replacen("Test site", "Test sitf", 1)).unwrap();
    let failure = Site::load(site.dir()).unwrap_err();
    assert!(failure.message.contains("marker") || failure.message.contains("digest"), "{}", failure.message);
    assert_eq!(failure.exit, 78);
}

#[test]
fn a_folder_of_the_first_form_loads_as_it_did() {
    let dir = TempDir::new("azproxy-site");
    let (folder, _) = first_form(&dir);
    let site = Site::load(&folder).unwrap();
    assert_eq!((site.version, site.name.as_str(), site.signer, site.files().len()), (3, "Old site", None, 2));
    assert!(site.meta.is_none());
    assert_eq!(site.not_found.as_deref(), Some("404.html"));
    assert_eq!(site.get("style.css").unwrap().etag, "tag1");
    assert_eq!(site.get("style.css").unwrap().br, None);
    assert!(matches!(site.find("/"), Found::File(file) if file.path == "index.html"));
}

#[test]
fn an_index_of_the_first_form_that_a_crash_cut_short_is_refused() {
    let dir = TempDir::new("azproxy-site");
    let (folder, _) = first_form(&dir);
    let file = folder.join("f").join("1");
    fs::write(&file, b"short").unwrap();
    assert!(Site::load(&folder).unwrap_err().message.contains("size"));
    fs::remove_file(&file).unwrap();
    assert_eq!(Site::load(&folder).unwrap_err().exit, 74);
}

#[test]
fn an_index_that_is_not_what_the_first_version_wrote_is_refused() {
    let dir = TempDir::new("azproxy-site");
    let (folder, good) = first_form(&dir);
    let idx = folder.join("site.idx");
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
        assert_eq!(Site::load(&folder).unwrap_err().exit, 78, "{what}");
    }
    fs::write(&idx, good.replacen("style.css", "index.html", 1)).unwrap();
    assert!(Site::load(&folder).is_err(), "two files with one path");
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

fn loaded_with(dir: &TempDir, files: &[(&str, &[u8])], limits: Option<&Limits>) -> Site {
    let keys = keyset();
    let (bytes, _) = container(&keys, SITE, 1, files);
    crate::fixtures::decode(&open(bytes, &keys), &dir.path().join("v")).unwrap();
    Site::load_with(&dir.path().join("v"), limits).unwrap()
}

fn kept(site: &Site, path: &str) -> (bool, bool, bool) {
    let pinned = site.pinned(site.get(path).unwrap());
    (pinned.identity.is_some(), pinned.br.is_some(), pinned.gzip.is_some())
}

#[test]
fn a_small_file_and_its_copies_are_kept_in_memory_and_a_large_one_is_read_from_the_disk() {
    let dir = TempDir::new("azproxy-site");
    let small = vec![b'a'; 100];
    let middle = vec![b'b'; 20 * 1024];
    let huge = vec![b'c'; PIN_FILE_BYTES as usize + 1];
    let files: [(&str, &[u8]); 7] = [("small.html", &small), ("variants/br/small.html", b"BRSMALL"), ("variants/gzip/small.html", b"GZSMALL"), ("middle.js", &middle), ("variants/br/middle.js", b"BRMID"), ("plain.css", &middle), ("huge.bin", &huge)];
    let site = loaded_with(&dir, &files, Some(&Limits::default()));
    assert_eq!(kept(&site, "small.html"), (true, true, true));
    assert_eq!(kept(&site, "middle.js"), (false, true, false), "a file of more than 16 KiB that has a copy is kept as its copy");
    assert_eq!(kept(&site, "plain.css"), (true, false, false));
    assert_eq!(kept(&site, "huge.bin"), (false, false, false), "a file of more than 1 MiB is read from the disk when it is asked for");
    assert_eq!(site.pinned_bytes(), 100 + 7 + 7 + 5 + 20 * 1024);
    let bytes = site.pinned(site.get("small.html").unwrap());
    assert_eq!((bytes.identity.as_deref(), bytes.br.as_deref(), bytes.gzip.as_deref()), (Some(&small[..]), Some(&b"BRSMALL"[..]), Some(&b"GZSMALL"[..])));
}

#[test]
fn no_limits_or_no_memory_keeps_no_body_and_a_tight_share_keeps_what_comes_first_that_fits() {
    let dir = TempDir::new("azproxy-site");
    let big = vec![b'x'; 20 * 1024];
    let files: [(&str, &[u8]); 3] = [("a.bin", &big), ("b.bin", &big), ("c.txt", &[b'y'; 100])];
    assert_eq!(loaded_with(&dir, &files, None).pinned_bytes(), 0);
    assert_eq!(loaded_with(&dir, &files, Some(&Limits { memory_mb: 0, ..Limits::default() })).pinned_bytes(), 0);
    // 16 MiB for 256 sites is 64 KiB each; half of what the table leaves is about 31 KiB.
    let tight = Limits { sites: 256, memory_mb: 16, ..Limits::default() };
    let site = loaded_with(&dir, &files, Some(&tight));
    assert_eq!((kept(&site, "a.bin").0, kept(&site, "b.bin").0, kept(&site, "c.txt").0), (true, false, true));
    assert_eq!(site.pinned_bytes(), 20 * 1024 + 100);
    assert!(site.pinned_bytes() <= tight.pin_bytes(site.memory_bytes()), "a version keeps at most what the share of its site allows");
}

#[test]
fn a_version_of_the_first_form_keeps_no_body_in_memory() {
    let dir = TempDir::new("azproxy-site");
    let (folder, _) = first_form(&dir);
    let site = Site::load_with(&folder, Some(&Limits::default())).unwrap();
    assert_eq!(site.pinned_bytes(), 0);
    assert_eq!(kept(&site, "index.html"), (false, false, false));
}

/// A web-lifted app as the lifter hands it over: two pages, a boot script, the engine and a layout module with a content hash in the name.
pub(crate) fn lifted_app() -> azlin_sdt::appdesc::AppDescription {
    use azlin_sdt::appdesc::{content_name, AppDescription, AppFile, RouteDesc, RuntimeDesc};
    let wasm = |stem: &str, bytes: &[u8], role: &str| {
        let mut content = b"\0asm\x01\0\0\0".to_vec();
        content.extend_from_slice(bytes);
        AppFile { path: content_name(stem, &content, "wasm"), bytes: content, role: role.to_string(), hashed: true, ..AppFile::default() }
    };
    let plain = |path: &str, bytes: &[u8], role: &str| AppFile { path: path.to_string(), bytes: bytes.to_vec(), role: role.to_string(), ..AppFile::default() };
    let core = wasm("/engine/core", b"core", "runtime");
    let main = wasm("/engine/main", b"main", "layout");
    let runtime = |id: &str, file: &AppFile| RuntimeDesc { id: id.to_string(), src: file.path.clone(), load: "eager".to_string(), requires: vec!["wasm".to_string()] };
    let route = |pattern: &str, first_paint: Option<&str>| RouteDesc { pattern: pattern.to_string(), layout: "main".to_string(), first_paint: first_paint.map(str::to_string), ..RouteDesc::default() };
    AppDescription {
        name: "Lifted".to_string(),
        hosts: vec!["lifted.test".to_string()],
        title: "Lifted".to_string(),
        lang: "en".to_string(),
        start: "/".to_string(),
        shell: "/index.html".to_string(),
        routes: vec![route("/", Some("/index.html")), route("/about", Some("/pages/about.html")), route("/user/:id", None), route("/user/new", None)],
        files: vec![
            plain("/index.html", b"<!DOCTYPE html><html><head><title>Lifted</title><style>body{margin:0}</style></head><body><script>window.az=1</script><script src=\"/engine/boot.js\"></script></body></html>\n", "shell"),
            plain("/pages/about.html", b"<!DOCTYPE html><html><head><title>About</title></head><body>about</body></html>\n", "shell"),
            plain("/engine/boot.js", b"boot();\n", "loader"),
            core.clone(),
            main.clone(),
        ],
        runtimes: vec![runtime("core", &core), runtime("main", &main)],
        persist: "none".to_string(),
        requires: vec!["cross-origin-isolation".to_string()],
        ..AppDescription::default()
    }
}

#[test]
fn a_packaged_web_lifted_app_answers_every_deep_link_with_its_shell_under_one_policy() {
    use azlin_sdt::{
        appdesc_write::{package_app, AppRequest},
        pack::FixedLedger,
    };
    let dir = TempDir::new("azproxy-app");
    let keys = keyset();
    let request = AppRequest { out_dir: dir.path(), now: 1_800_000_000, generator: "azproxy test" };
    let made = package_app(&lifted_app(), &request, &mut FixedLedger { site_id: SITE, highest: None }, &keys.owner, &azlin_sdt::Limits::default(), &mut azul_crypto::rng::OsRng).unwrap();
    assert_eq!(made.packaged.name, "Lifted");
    let opened = open(fs::read(&made.path).unwrap(), &keys);
    crate::fixtures::decode(&opened, &dir.path().join("v")).unwrap();
    let site = Site::load(&dir.path().join("v")).unwrap();
    let routed = |path: &str| match site.route(path, None) {
        Route::File { file, status } => format!("{} {status}", file.path),
        Route::Redirect { to, status } => format!("redirect {to} {status}"),
        Route::Folder(to) => format!("redirect {to} 301"),
        Route::Denied(_) => "denied".to_string(),
        Route::MissingFile(_) => "missing file".to_string(),
        Route::Missing => "missing".to_string(),
    };
    assert_eq!(routed("/"), "index.html 200");
    assert_eq!(routed("/index.html"), "index.html 200");
    assert_eq!(routed("/about"), "pages/about.html 200", "the pre-rendered page of a static route");
    assert_eq!(routed("/about/"), "pages/about.html 200");
    for path in ["/user/42", "/user/42/", "/user/new", "/user/new/", "/user/a-b_c"] {
        assert_eq!(routed(path), "index.html 200", "{path}");
    }
    for path in ["/user/", "/user/42/more", "/nope", "/about/more"] {
        assert_eq!(routed(path), "missing", "{path}");
    }
    assert_eq!(routed("/engine/missing.js"), "missing file");
    assert_eq!(routed("/engine/boot.js"), "engine/boot.js 200");
    assert_eq!(routed("/app/routes.json"), "app/routes.json 200");
    // The shell answers a deep link under the policy of the app, and the hash of its inline script is in it.
    let Route::File { file, .. } = site.route("/user/42", None) else { panic!("a deep link has a file") };
    let dress = site.dress(file, "/user/42");
    let header = |name: &str| dress.extra.iter().find(|(known, _)| known == name).map(|(_, value)| value.clone());
    let policy = header("Content-Security-Policy").expect("the shell has a policy at a deep link");
    assert!(policy.starts_with("default-src 'none'; script-src 'self' 'wasm-unsafe-eval' 'sha256-"), "{policy}");
    assert!(!policy.contains("'unsafe-inline'"), "{policy}");
    assert_eq!(header("X-Content-Type-Options").as_deref(), Some("nosniff"));
    assert_eq!(header("Cross-Origin-Opener-Policy").as_deref(), Some("same-origin"), "the edge adds the two headers of isolation");
    assert_eq!(header("Cross-Origin-Embedder-Policy").as_deref(), Some("require-corp"));
    assert_eq!(dress.cache_control, "no-cache", "a page is asked for again each time");
    // The engine has a content hash in its name: kept for a year.
    let engine = site.files().iter().find(|file| file.path.starts_with("engine/core.")).expect("the engine file");
    assert_eq!(site.dress(engine, &format!("/{}", engine.path)).cache_control, "public, max-age=31536000, immutable");
}

#[test]
fn the_identity_of_a_version_is_read_from_its_head_and_no_file_of_it_is_read() {
    let dir = TempDir::new("azproxy-site");
    let (site, _) = decoded(&dir);
    let folder = dir.path().join("v");
    let live = Live::read(&folder).unwrap();
    assert_eq!((live.version, live.root, live.site_id, live.until), (3, site.root, SITE, None));
    assert_eq!(live.dir.as_deref(), Some(folder.as_path()));
    assert_eq!(Live::of(&site), live);
    // A file with the size it had and other bytes: the version no longer loads, and its head still reads, so it can be replaced.
    let size = fs::metadata(folder.join("f").join("0")).unwrap().len() as usize;
    fs::write(folder.join("f").join("0"), vec![b'x'; size]).unwrap();
    assert!(Site::load(&folder).is_err(), "the digest of the file is compared");
    assert_eq!(Live::read(&folder).unwrap(), live);
    // The load of a folder that was just written does not hash it a second time, and finds a file that is gone.
    assert!(Site::load_decoded(&folder, None).is_ok(), "a folder that was just written is not hashed a second time");
    fs::remove_file(folder.join("f").join("0")).unwrap();
    assert!(Site::load_decoded(&folder, None).is_err(), "a file that is gone is found");
    // A folder that is not whole has no identity.
    fs::remove_file(folder.join(COMPLETE_FILE)).unwrap();
    assert!(Live::read(&folder).is_err());
}

#[test]
fn the_signed_end_of_a_version_is_in_its_head_and_in_the_site() {
    let dir = TempDir::new("azproxy-site");
    let keys = keyset();
    let (bytes, _) = crate::fixtures::container_ending(&keys, &crate::fixtures::authored(""), SITE, 4, &small_site(), 1_000, Some(2_500_000_000));
    crate::fixtures::decode(&open(bytes, &keys), &dir.path().join("v")).unwrap();
    let site = Site::load(&dir.path().join("v")).unwrap();
    assert_eq!(site.until(), Some(2_500_000_000));
    assert_eq!(Live::read(&dir.path().join("v")).unwrap().until, Some(2_500_000_000));
    assert_eq!(Live::of(&site).until, Some(2_500_000_000));
}

#[test]
fn the_tag_of_a_file_is_made_of_its_content_and_its_type() {
    let digest = format!("sha256-{}", "ab".repeat(32));
    let (html, plain) = (etag_of(&digest, "text/html; charset=utf-8"), etag_of(&digest, "text/plain; charset=utf-8"));
    assert_ne!(html, plain, "a change of the type alone is a new tag, so a browser that asks with the old one gets the file");
    assert_eq!(html, etag_of(&digest, "text/html; charset=utf-8"), "the same on every proxy");
    assert_eq!((html.len(), plain.len()), (22, 22), "16 bytes in base64url, as before");
    assert!(html.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'));
    assert_ne!(html, etag_of(&format!("sha256-{}", "ac".repeat(32)), "text/html; charset=utf-8"), "the content is in it");
    assert_eq!(etag_of("not a digest", "text/html"), "not a digest", "a digest that is no hash is kept as it was");
}

#[test]
fn two_files_with_other_bytes_have_other_tags_and_the_tag_is_the_one_the_answer_names() {
    let dir = TempDir::new("azproxy-site");
    let (site, _) = decoded(&dir);
    let tags: std::collections::HashSet<&str> = site.files().iter().map(|file| file.etag.as_str()).collect();
    assert_eq!(tags.len(), 4, "{tags:?}");
    assert!(site.files().iter().all(|file| file.etag.len() == 22));
}

#[test]
fn load_with_budget_and_without_bodies_preserve_the_index() {
    let dir = TempDir::new("azproxy-site");
    let big = vec![b'z'; 8 * 1024];
    let files: [(&str, &[u8]); 2] = [("a.bin", &big), ("b.txt", b"hello")];
    let (bytes, _) = container(&keyset(), SITE, 1, &files);
    crate::fixtures::decode(&open(bytes, &keyset()), &dir.path().join("v")).unwrap();
    let full = Site::load_with_budget(&dir.path().join("v"), 64 * 1024).unwrap();
    assert_eq!(full.pinned_bytes(), (8 * 1024 + 5) as u64);
    let partial = Site::load_with_budget(&dir.path().join("v"), 1024).unwrap();
    assert_eq!(partial.pinned_bytes(), 5);
    let stripped = full.without_bodies();
    assert_eq!(stripped.pinned_bytes(), 0);
    assert_eq!(stripped.files().len(), full.files().len());
    assert_eq!(stripped.memory_bytes(), full.memory_bytes());
}

/// A package from before the packer refused such files: they lie in it, and nobody gets them, whether we send the files or PHP does.
#[test]
fn the_settings_and_the_source_in_an_old_package_are_sent_to_nobody() {
    let secret = [".env", ".env.production", ".git/config", ".htpasswd", "lib/htpasswd", "lib/_htaccess", "config.inc", "index.php.bak", "lib/.db.php.swp", "shop.p12"];
    let files: Vec<&str> = secret.iter().copied().chain(["index.html", "a.css", ".well-known/security.txt"]).collect();
    for name in ["static", "php"] {
        let dir = TempDir::new("azproxy-site");
        let site = of_template(&dir, name, &files);
        for path in secret {
            assert_eq!(answer(&site, &format!("/{path}")), "403", "{name}: {path}");
        }
        assert_eq!((answer(&site, "/a.css").as_str(), answer(&site, "/.well-known/security.txt").as_str()), ("200 a.css", "200 .well-known/security.txt"), "{name}");
    }
    // PHP may hold a file that is not in the package: in the folder where the app writes.
    let dir = TempDir::new("azproxy-site");
    assert_eq!(answer(&of_template(&dir, "php", &["index.html"]), "/uploads/config.inc"), "403");
    // Where no such file is, the address is one like all others.
    let dir = TempDir::new("azproxy-site");
    assert_ne!(answer(&of_template(&dir, "static", &["index.html"]), "/src/config.inc"), "403");
}
