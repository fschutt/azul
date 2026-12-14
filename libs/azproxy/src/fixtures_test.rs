//! What the tests of azproxy share: a key set, a container built with the writer of `azlin-sdt` from a few
//! files, and a folder drive to put it in.

use std::{io::Cursor, path::Path};

use azlin_sdt::{write, BridgeKey, Build, Container, Input, Keys, Limits, OpenOptions, OwnerKeys, Recipient, Suite, Written};
use azul_crypto::rng::OsRng;

pub const SITE: [u8; 16] = [0xa1; 16];

pub struct Keyset {
    pub owner: OwnerKeys,
    pub bridge: BridgeKey,
}

pub fn keyset() -> Keyset {
    let mut rng = OsRng;
    Keyset { owner: OwnerKeys::generate(Suite::DEFAULT, &mut rng).unwrap(), bridge: BridgeKey::generate(Suite::DEFAULT, &mut rng).unwrap() }
}

/// A signed container of `site` at `version` holding `files`, readable by the bridge and by the owner.
pub fn container(keys: &Keyset, site: [u8; 16], version: u64, files: &[(&str, &[u8])]) -> (Vec<u8>, Written) {
    let mut build = Build::new(keys.owner.suite, "Test site", site, [(version % 250) as u8 + 1; 16], version, 1_800_000_000);
    build.recipients = vec![Recipient { public: keys.bridge.slot_public(), for_bridge: true }, Recipient { public: keys.owner.slot_public(), for_bridge: false }];
    let inputs: Vec<Input> = files.iter().map(|(path, bytes)| Input { path: if path.starts_with('/') { (*path).to_string() } else { format!("/{path}") }, content: Box::new(bytes.to_vec()) }).collect();
    let secrets = Keys { root: &keys.owner.root, signer: Some(&*keys.owner.signing_seed) };
    let mut out = Cursor::new(Vec::new());
    let written = write(&mut out, &build, &secrets, &inputs, &Limits::default(), &mut OsRng).unwrap();
    (out.into_inner(), written)
}

/// The same container opened with the proxy's key.
pub fn open(bytes: Vec<u8>, keys: &Keyset) -> Container<Vec<u8>> {
    Container::open(bytes, &keys.bridge.slot_secret, &OpenOptions::default()).unwrap()
}

/// The files of a small site: a front page, a page in a folder, a style sheet, a 404 page.
pub fn small_site() -> Vec<(&'static str, &'static [u8])> {
    vec![("index.html", b"<h1>front</h1>"), ("docs/index.html", b"<h1>docs</h1>"), ("style.css", b"body{margin:0}"), ("404.html", b"<h1>not here</h1>")]
}

/// Puts `bytes` into the folder `drive` under `name` (made with the parent folders), with the date `stamp` (seconds since
/// 1970): two files that are put one after the other differ in their date, whatever their size.
pub fn put(drive: &Path, name: &str, bytes: &[u8], stamp: u64) {
    let path = drive.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(stamp)).unwrap();
}
