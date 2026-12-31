use azul_storage::testing::TempDir;

use super::*;

fn put(root: &Path, name: &str, bytes: &[u8]) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn paths(inputs: &[Input]) -> Vec<&str> {
    inputs.iter().map(|input| input.path.as_str()).collect()
}

#[test]
fn the_files_come_back_sorted_with_a_slash_in_front_and_the_finder_file_is_left_out() {
    let dir = TempDir::new("sdt-folder");
    put(dir.path(), "index.html", b"<h1>x</h1>");
    put(dir.path(), "docs/b.css", b"b");
    put(dir.path(), "docs/a.css", b"a");
    put(dir.path(), ".DS_Store", b"junk");
    put(dir.path(), "docs/.DS_Store", b"junk");
    put(dir.path(), "._index.html", b"\x00\x05\x16\x07junk");
    put(dir.path(), "docs/._a.css", b"\x00\x05\x16\x07junk");
    fs::create_dir_all(dir.path().join("empty")).unwrap();
    let found = inputs(dir.path(), &Limits::default()).unwrap();
    assert_eq!(paths(&found), ["/docs/a.css", "/docs/b.css", "/index.html"]);
    assert_eq!(found[2].content.read().unwrap(), b"<h1>x</h1>");
    assert!(is_left_out(".DS_Store"));
    assert!(is_left_out("._favicon.svg"));
    assert!(!is_left_out("._"));
    assert!(!is_left_out(".well-known"));
}

#[test]
fn a_page_made_from_the_files_opens_again_with_the_same_bytes() {
    use crate::{reader::{Container, OpenOptions}, writer::{write, Build, Keys, Recipient}, keys::{BridgeKey, OwnerKeys}, suite::Suite};
    use azul_crypto::rng::OsRng;
    let dir = TempDir::new("sdt-folder");
    put(dir.path(), "index.html", b"front");
    put(dir.path(), "a/b/c.txt", b"deep");
    let found = inputs(dir.path(), &Limits::default()).unwrap();
    let (owner, bridge) = (OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap(), BridgeKey::generate(Suite::DEFAULT, &mut OsRng).unwrap());
    let mut build = Build::new(Suite::DEFAULT, "T", [1; 16], [2; 16], 1, 1_800_000_000);
    build.recipients = vec![Recipient { public: bridge.slot_public(), for_bridge: true }, Recipient { public: owner.slot_public(), for_bridge: false }];
    let mut out = std::io::Cursor::new(Vec::new());
    write(&mut out, &build, &Keys { root: &owner.root, signer: Some(&*owner.signing_seed) }, &found, &Limits::default(), &mut OsRng).unwrap();
    let container = Container::open(out.into_inner(), &bridge.slot_secret, &OpenOptions::default()).unwrap();
    let mut seen = Vec::new();
    container.for_each_file(|row, body| {
        seen.push((row.path.clone(), body.to_vec()));
        Ok(())
    }).unwrap();
    assert_eq!(seen, [("/a/b/c.txt".to_string(), b"deep".to_vec()), ("/index.html".to_string(), b"front".to_vec())]);
}

#[test]
fn a_link_is_refused_and_a_file_that_is_not_a_folder_is_not_walked() {
    let dir = TempDir::new("sdt-folder");
    put(dir.path(), "real.txt", b"x");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.path().join("real.txt"), dir.path().join("link.txt")).unwrap();
        let error = inputs(dir.path(), &Limits::default()).err().unwrap();
        assert_eq!(error.code, "sdt-folder-link");
        assert!(error.detail.contains("link.txt"), "{}", error.detail);
    }
    assert_eq!(inputs(&dir.path().join("real.txt"), &Limits::default()).err().unwrap().code, "sdt-input-folder");
    assert_eq!(inputs(&dir.path().join("nothing"), &Limits::default()).err().unwrap().code, "sdt-io");
}

#[test]
fn the_caps_stop_the_walk_with_the_setting_that_raises_them() {
    let dir = TempDir::new("sdt-folder");
    for n in 0..5 {
        put(dir.path(), &format!("f{n}.txt"), b"x");
    }
    let few = Limits { entries: 3, ..Limits::default() };
    let error = inputs(dir.path(), &few).err().unwrap();
    assert_eq!(error.code, "sdt-too-large");
    assert!(error.detail.contains("entries"), "{}", error.detail);
    let short = Limits { path_bytes: 5, ..Limits::default() };
    let error = inputs(dir.path(), &short).err().unwrap();
    assert!(error.detail.contains("path-bytes"), "{}", error.detail);
}

#[test]
fn a_secret_name_is_left_to_the_writer_to_refuse() {
    let dir = TempDir::new("sdt-folder");
    put(dir.path(), ".env", b"KEY=1");
    let found = inputs(dir.path(), &Limits::default()).unwrap();
    assert_eq!(paths(&found), ["/.env"]);
}

const APP: &[u8] = br#"{"app": {"shell": "/app.html", "state": {"persist": "none"}}, "runtimes": [{"id": "m", "src": "/m.wasm", "load": "idle"}]}"#;

#[test]
fn the_declaration_file_is_read_and_left_out_at_the_top_of_the_folder_and_only_there() {
    let dir = TempDir::new("sdt-folder");
    put(dir.path(), "index.html", b"x");
    put(dir.path(), "app.html", b"a");
    put(dir.path(), "m.wasm", b"\0asm");
    put(dir.path(), "docs/.sdt-app.json", b"{}");
    put(dir.path(), ".sdt-app.json", APP);
    let found = inputs(dir.path(), &Limits::default()).unwrap();
    assert_eq!(paths(&found), ["/app.html", "/docs/.sdt-app.json", "/index.html", "/m.wasm"]);
    let declared = declaration(dir.path()).unwrap();
    assert_eq!(declared.app.unwrap().shell, "/app.html");
    assert_eq!((declared.runtimes[0].id.as_str(), declared.runtimes[0].size), ("m", 0));
}

#[test]
fn a_folder_without_the_file_declares_nothing() {
    let dir = TempDir::new("sdt-folder");
    put(dir.path(), "index.html", b"x");
    assert!(declaration(dir.path()).unwrap().is_empty());
    put(dir.path(), ".sdt-app.json", b"{}");
    assert!(declaration(dir.path()).unwrap().is_empty());
}

#[test]
fn a_declaration_that_cannot_be_built_is_refused_with_its_file_in_the_sentence() {
    let dir = TempDir::new("sdt-folder");
    for (text, word) in [("{", ""), ("[]", "must be an object"), (r#"{"app": {"shell": "x"}}"#, "app.shell"), (r#"{"apps": {}}"#, "apps")] {
        put(dir.path(), ".sdt-app.json", text.as_bytes());
        let error = declaration(dir.path()).unwrap_err();
        assert_eq!(error.code, "sdt-input-declaration", "{text}: {error}");
        assert!(error.detail.starts_with(".sdt-app.json: ") && error.detail.contains(word), "{text}: {}", error.detail);
    }
    put(dir.path(), ".sdt-app.json", &vec![b' '; 70_000]);
    let error = declaration(dir.path()).unwrap_err();
    assert!(error.detail.contains("65536"), "{}", error.detail);
}

#[test]
fn a_declaration_that_is_a_folder_or_a_link_is_refused() {
    let dir = TempDir::new("sdt-folder");
    fs::create_dir_all(dir.path().join(".sdt-app.json")).unwrap();
    assert!(declaration(dir.path()).unwrap_err().detail.contains("plain file"));
    #[cfg(unix)]
    {
        let other = TempDir::new("sdt-folder");
        put(other.path(), "real.json", b"{}");
        std::os::unix::fs::symlink(other.path().join("real.json"), other.path().join(".sdt-app.json")).unwrap();
        assert!(declaration(other.path()).unwrap_err().detail.contains("plain file"));
    }
}
