use azul_storage::testing::TempDir;

use super::{
    super::{
        ask::Ask,
        bed::{text, version},
        copy::DateLine,
    },
    *,
};
use crate::http;

/// The head of a file from memory and the one of every other way to it.
fn heads(site: &Site, copy: &Copy, address: &str, encoding: &str, accept: &str) -> (Vec<String>, Vec<String>) {
    let mut out = Vec::new();
    let body = copy.answer(&Ask { accept_encoding: encoding, accept, ..Ask::default() }, &DateLine::at(1_800_000_000), true, false, &mut out).map(|body| body.to_vec());
    let request = http::parse(format!("GET {address} HTTP/1.1\r\nHost: x\r\nAccept: {accept}\r\nAccept-Encoding: {encoding}").as_bytes()).unwrap();
    let mut response = http::respond(Some(site), &request, 1_800_000_000);
    http::set_connection(&mut response, true);
    let mut other = Vec::new();
    http::write_response(&mut other, &response, Some(site)).unwrap();
    let (head, rest) = super::super::copy::body_of(&other).unwrap();
    assert_eq!(rest, body.unwrap(), "{address}");
    let lines = |head: &[u8]| {
        let mut lines: Vec<String> = String::from_utf8_lossy(head).lines().map(str::to_string).collect();
        lines.sort();
        lines
    };
    (lines(&out), lines(head))
}

#[test]
fn a_file_from_memory_is_the_same_answer_as_from_the_long_way() {
    let dir = TempDir::new("kept");
    let page = "<h1>front</h1>".repeat(200);
    let site = version(&dir, 1, &text("static", "[optimize]\nvariants = [\"br\", \"gzip\"]\n\n[[header]]\nmatch = \"/*\"\nset = { X-Frame-Options = \"DENY\" }\n"), &[("index.html", page.as_bytes()), ("a b.html", b"x"), ("docs/index.html", b"docs"), ("404.html", b"no")]);
    let files = files_of(&site, &BTreeSet::new(), &Pins::default());
    let mut names: Vec<&str> = files.keys().map(|name| &**name).collect();
    names.sort_unstable();
    assert_eq!(names, ["/", "/404.html", "/docs/", "/docs/index.html", "/index.html"], "a name that is encoded in an address goes the long way");
    for address in ["/", "/docs/", "/index.html"] {
        for encoding in ["br", "gzip", ""] {
            let (memory, disk) = heads(&site, &files[address], address, encoding, "");
            assert_eq!(memory, disk, "{address} {encoding}");
        }
    }
}

#[test]
fn a_picture_from_memory_goes_out_in_the_form_that_the_browser_names() {
    let dir = TempDir::new("kept");
    let site = version(&dir, 1, &text("static", ""), &[("index.html", b"x"), ("a.png", &[b'P'; 900]), ("_azl/pic/avif/a.png", &[b'A'; 90]), ("_azl/pic/webp/a.png", &[b'W'; 300]), ("b.png", &[b'B'; 900])]);
    let files = files_of(&site, &BTreeSet::new(), &Pins::default());
    let (picture, other) = (&files["/a.png"], &files["/b.png"]);
    for (accept, kind) in [("image/avif,image/webp,*/*;q=0.8", "image/avif"), ("image/webp,*/*", "image/webp"), ("image/avif;q=0,image/webp", "image/webp"), ("image/*,*/*", "image/png"), ("", "image/png")] {
        let copy = picture.shown(accept);
        assert_eq!(copy.parts.content_type, kind, "{accept}");
        let (memory, disk) = heads(&site, copy, "/a.png", "br", accept);
        assert_eq!(memory, disk, "{accept}");
        assert!(memory.contains(&"Vary: Accept".to_string()), "{memory:?}");
        assert!(Arc::ptr_eq(other.shown(accept), other), "a picture without other forms is what it is");
    }
    assert!(!files.keys().any(|name| name.contains("_azl")), "a form has no address of its own");
    assert!(picture.bytes() > other.bytes() + 390, "the forms count as memory of the picture");
}

#[test]
fn the_runtime_is_held_whatever_its_size_and_once_for_all_sites() {
    let dir = TempDir::new("kept");
    // Larger than any file that a site holds in memory by itself.
    let wasm: Vec<u8> = (0..3 * 1024 * 1024u32).map(|n| (n % 251) as u8).collect();
    let runtime: [(&str, &[u8]); 5] = [("index.php", b"<?php"), ("_azl/rt/0123456789abcdef/php.wasm", &wasm), ("_azl/sw.js", b"sw"), ("_azl/statements.toml", b"[secret]"), ("static/a.css", b"body{}")];
    let (one, two) = (version(&dir, 1, &text("wasix", ""), &runtime), version(&dir, 2, &text("wasix", ""), &runtime));
    let pins = Pins::default();
    let loads: BTreeSet<String> = ["/static/a.css".to_string(), "/index.php".to_string(), "/nobody.css".to_string()].into();
    let (first, second) = (files_of(&one, &loads, &pins), files_of(&two, &loads, &pins));
    let mut names: Vec<&str> = first.keys().map(|name| &**name).collect();
    names.sort_unstable();
    assert_eq!(names, ["/_azl/rt/0123456789abcdef/php.wasm", "/_azl/sw.js", "/static/a.css"], "no list of statements and no source of the app");
    let php = |files: &Files| Arc::clone(&files["/_azl/rt/0123456789abcdef/php.wasm"]);
    assert!(Arc::ptr_eq(&php(&first).parts.plain, &php(&second).parts.plain), "one piece of memory");
    assert_eq!((php(&first).parts.cache_control.as_str(), first["/_azl/sw.js"].parts.cache_control.as_str()), (IMMUTABLE, REVALIDATE));
    assert!(pins.size().1 < 4 * 1024 * 1024);
    drop((first, second, one, two));
    assert_eq!(pins.size(), (0, 0), "nobody holds it any more");
}

#[test]
fn what_the_version_closes_is_not_in_memory() {
    let dir = TempDir::new("kept");
    let closes = "[access]\nmode = \"passkeys\"\nrequire = [\"/members/*\", \"/team/index.html\"]\n";
    let site = version(&dir, 1, &text("static", closes), &[("index.html", b"front"), ("members/index.html", b"members"), ("team/index.html", b"team"), ("members/report.0123456789abcdef.pdf", b"report")]);
    let files = files_of(&site, &BTreeSet::new(), &Pins::default());
    let mut names: Vec<&str> = files.keys().map(|name| &**name).collect();
    names.sort_unstable();
    assert_eq!(names, ["/", "/index.html"]);
}

#[test]
fn a_script_of_the_version_before_is_still_given_by_a_site_with_a_page_for_every_address() {
    let dir = TempDir::new("kept");
    let site = version(&dir, 1, &text("static", "[[rewrite]]\nfrom = \"/*\"\nto = \"/index.html\"\n"), &[("index.html", b"x"), ("404.html", b"none")]);
    assert!(outlives(&site, "/assets/about.0123456789abcdef.js"));
    assert!(!outlives(&site, "/index.html") && !outlives(&site, "/about"));
}
