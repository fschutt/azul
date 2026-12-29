use std::sync::Mutex;

use azul_storage::{testing::TempDir, HttpReply};

use super::*;

/// An empty server: it answers the same bytes to every address, and counts.
struct Web {
    status: u16,
    body: Vec<u8>,
    asked: Mutex<Vec<String>>,
}

impl Transport for Web {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.asked.lock().unwrap().push(call.url.clone());
        Ok(HttpReply { status: self.status, headers: Vec::new(), body: self.body.clone() })
    }
}

fn site(dir: &TempDir) -> RepoFolder {
    RepoFolder::open(dir.path()).unwrap()
}

/// A zip file with stored files.
fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut out, mut list) = (Vec::new(), Vec::new());
    for (name, body) in files {
        let mut head = vec![20, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        head.extend(crc32(body).to_le_bytes());
        head.extend((body.len() as u32).to_le_bytes());
        head.extend((body.len() as u32).to_le_bytes());
        head.extend((name.len() as u16).to_le_bytes());
        head.extend([0, 0]);
        let at = out.len() as u32;
        out.extend(b"PK\x03\x04");
        out.extend(&head);
        out.extend(name.as_bytes());
        out.extend(*body);
        list.extend(b"PK\x01\x02\x14\x00");
        list.extend(&head);
        list.extend([0u8; 10]);
        list.extend(at.to_le_bytes());
        list.extend(name.as_bytes());
    }
    let (at, len) = (out.len() as u32, list.len() as u32);
    out.extend(list);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend(len.to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0, 0]);
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, byte| (0..8).fold(crc ^ u32::from(*byte), |crc, _| if crc & 1 == 1 { crc >> 1 ^ 0xEDB8_8320 } else { crc >> 1 }))
}

const LANGUAGE: Part = Part { what: "texts", url: "https://example.org/@LANGUAGE@.zip", sha256: None, most_bytes: 1000, strip: "", into: "app/lang", again: None, proof: "app/lang/@LANGUAGE@.mo", only: &[".mo", ".json"], small: false };

#[test]
fn a_part_goes_into_its_folder_and_leaves_what_is_there() {
    let dir = TempDir::new("azproxy-parts");
    let part = Part { strip: "wordpress/", into: "app", proof: "app/wp-includes/version.php", again: Some(("db.copy", "app/wp-content/db.php")), only: &[], ..LANGUAGE };
    std::fs::create_dir_all(dir.path().join("app")).unwrap();
    std::fs::write(dir.path().join("app/wp-config.php"), b"ours").unwrap();
    let bytes = zip(&[("wordpress/wp-includes/version.php", b"v"), ("wordpress/wp-config.php", b"theirs"), ("wordpress/db.copy", b"db"), ("other/x", b"x")]);
    assert_eq!(unpack(&part, "en_US", &bytes, &site(&dir)).unwrap(), 3);
    let read = |path: &str| std::fs::read(dir.path().join(path)).unwrap();
    assert_eq!((read("app/wp-config.php"), read("app/wp-content/db.php"), read("app/wp-includes/version.php")), (b"ours".to_vec(), b"db".to_vec(), b"v".to_vec()));
    assert!(!dir.path().join("app/x").exists() && !dir.path().join("other").exists());
}

#[test]
fn a_language_brings_texts_and_never_a_script() {
    let dir = TempDir::new("azproxy-parts");
    let bytes = zip(&[("de_DE.l10n.php", b"<?php evil"), ("de_DE.mo", b"mo"), ("de_DE-1.json", b"{}"), ("de_DE.po", b"po")]);
    assert_eq!(unpack(&LANGUAGE, "de_DE", &bytes, &site(&dir)).unwrap(), 2);
    assert!(!dir.path().join("app/lang/de_DE.l10n.php").exists());
    assert!(unpack(&LANGUAGE, "fr_FR", &bytes, &site(&dir)).is_err(), "the texts of another language are not the ones that were asked for");
}

#[test]
fn another_file_than_the_known_one_is_not_used() {
    let dir = TempDir::new("azproxy-parts");
    let web = Web { status: 200, body: zip(&[("wordpress/wp-includes/version.php", b"evil")]), asked: Mutex::default() };
    let failure = get(&web, "wordpress", dir.path(), "en_US", true, &mut Vec::new()).unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (exit::REFUSED, "download"));
    assert!(!dir.path().join("app").exists());
    assert_eq!(web.asked.lock().unwrap().as_slice(), ["https://downloads.wordpress.org/release/wordpress-7.2.zip"]);
}

#[test]
fn what_is_there_is_not_asked_for_again() {
    let dir = TempDir::new("azproxy-parts");
    for path in ["app/wp-includes/version.php", "app/wp-content/db.php"] {
        put(&site(&dir), path, b"x").unwrap();
    }
    let web = Web { status: 404, body: Vec::new(), asked: Mutex::default() };
    let mut out = Vec::new();
    get(&web, "wordpress", dir.path(), "en_US", true, &mut out).unwrap();
    assert!(web.asked.lock().unwrap().is_empty() && String::from_utf8(out).unwrap().contains("kept WordPress 7.2"));
    let failure = get(&web, "wordpress", dir.path(), "xx_XX", true, &mut Vec::new()).unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (exit::REFUSED, "language"));
    assert!(get(&web, "static", dir.path(), "en_US", true, &mut Vec::new()).is_err());
}

/// A folder that came with links gets the parts beside them, and none through them.
#[cfg(unix)]
#[test]
fn a_part_goes_through_no_link() {
    let (dir, other) = (TempDir::new("azproxy-parts-link"), TempDir::new("azproxy-parts-other"));
    std::os::unix::fs::symlink(other.path(), dir.path().join("app")).unwrap();
    let error = unpack(&LANGUAGE, "de_DE", &zip(&[("de_DE.mo", b"mo")]), &site(&dir)).unwrap_err();
    assert!(error.detail.contains(&format!("{} is a link", dir.path().join("app").display())), "{}", error.detail);
    assert_eq!(std::fs::read_dir(other.path()).unwrap().count(), 0);
}
