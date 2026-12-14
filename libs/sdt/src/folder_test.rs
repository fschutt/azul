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
    fs::create_dir_all(dir.path().join("empty")).unwrap();
    let found = inputs(dir.path(), &Limits::default()).unwrap();
    assert_eq!(paths(&found), ["/docs/a.css", "/docs/b.css", "/index.html"]);
    assert_eq!(found[2].content.read().unwrap(), b"<h1>x</h1>");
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
