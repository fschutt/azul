//! A store with one release of azci in it, and what happens when a part of the release is missing or wrong.

use std::collections::BTreeMap;

use serde_json::json;

use super::*;
use crate::{cache_trust::Signing, replicate::Table};

const PROGRAM: &[u8] = b"the program azci";
const TARGET: &str = "x86_64-unknown-linux-musl";

fn azci(version: &str) -> BTreeSet<Key> {
    BTreeSet::from([("azci".to_string(), version.to_string(), TARGET.to_string())])
}

/// A store in memory: each file is one chunk.
struct Memory(BTreeMap<String, String>);

impl ToolSource for Memory {
    fn tools(&self) -> Result<Vec<Row>, String> {
        Ok(Vec::new())
    }

    fn tables(&self) -> Result<Vec<Table>, String> {
        Ok(Vec::new())
    }

    fn chunk(&self, digest: &str, _: &Stored, _: u64) -> Result<String, String> {
        self.0.get(digest).cloned().ok_or_else(|| format!("{digest} is missing"))
    }
}

struct Release {
    store: Memory,
    rows: Vec<Row>,
    key: Signing,
}

fn manifest(serial: &str, program: &[u8]) -> String {
    let sha256 = encode_hex(&azul_crypto::hash::sha256_parts(&[program]));
    format!("azlin-install-manifest 1\nprogram azci\nversion 0.2.0\nserial {serial}\nissued 1\nfile x86_64-linux azci-x86_64-linux {sha256} {}\n", program.len())
}

impl Release {
    fn new(manifest: &str) -> Release {
        let key = Signing::generate().unwrap();
        let signature = cache_trust::seal_pool_list(key.signing_keys(), manifest.as_bytes()).unwrap();
        let mut made = Release { store: Memory(BTreeMap::new()), rows: Vec::new(), key };
        made.add("azci", TARGET, PROGRAM);
        made.add("azci-install", "manifest", manifest.as_bytes());
        made.add("azci-install", "manifest.sig", &signature);
        made
    }

    fn add(&mut self, name: &str, target: &str, data: &[u8]) {
        let digest = replicate::sha384(|out| out.write_all(data).map_err(|e| e.to_string())).unwrap();
        let row = json!({"name": name, "version": "9", "target": target, "digest": digest, "size": data.len(), "chunks": 1});
        self.rows.push(row.as_object().unwrap().clone());
        self.store.0.insert(digest, encode_hex(data));
    }

    fn without(mut self, target: &str) -> Release {
        self.rows.retain(|row| field(row, "target") != target);
        self
    }

    fn judge(&self) -> Result<Released, String> {
        signed_by_their_release(&self.store, &self.rows, &self.key.verify_keys())
    }
}

#[test]
fn a_file_that_the_signed_manifest_names_belongs_to_the_release() {
    let mut release = Release::new(&manifest("9", PROGRAM));
    release.add("bash", "wasm32-wasix", b"a tool");
    assert_eq!(release.judge().unwrap(), Released { files: azci("9"), without_manifest: BTreeSet::new() });
}

#[test]
fn a_manifest_without_its_signature_stops_the_list() {
    let why = Release::new(&manifest("9", PROGRAM)).without("manifest.sig").judge().unwrap_err();
    assert_eq!(why, "azci 9: the store has the row azci-install manifest, and the row azci-install manifest.sig is missing");
}

#[test]
fn a_signature_without_its_manifest_stops_the_list() {
    let why = Release::new(&manifest("9", PROGRAM)).without("manifest").judge().unwrap_err();
    assert_eq!(why, "azci 9: the store has the row azci-install manifest.sig, and the row azci-install manifest is missing");
}

#[test]
fn a_program_without_a_manifest_is_a_tool_like_the_others() {
    let release = Release::new(&manifest("9", PROGRAM)).without("manifest").without("manifest.sig");
    assert_eq!(release.judge().unwrap(), Released::default());
}

#[test]
fn a_version_without_a_manifest_is_named_when_another_version_has_one() {
    let mut release = Release::new(&manifest("9", PROGRAM));
    let mut old = release.rows[0].clone();
    old.insert("version".to_string(), json!("1"));
    release.rows.push(old);
    assert_eq!(release.judge().unwrap(), Released { files: azci("9"), without_manifest: azci("1") });
}

#[test]
fn a_manifest_of_another_file_or_another_serial_stops_the_list() {
    let why = Release::new(&manifest("9", b"another program!")).judge().unwrap_err();
    assert!(why.contains("azci 9 (x86_64-unknown-linux-musl): the signed manifest of this version names other files"), "{why}");
    let why = Release::new(&manifest("8", PROGRAM)).judge().unwrap_err();
    assert!(why.contains("it is not the manifest of serial 9"), "{why}");
}

#[test]
fn a_manifest_that_another_key_signed_stops_the_list() {
    let mut release = Release::new(&manifest("9", PROGRAM));
    release.key = Signing::generate().unwrap();
    let why = release.judge().unwrap_err();
    assert!(why.contains("the manifest is not signed by the release key"), "{why}");
}

#[test]
fn a_file_with_other_bytes_or_more_bytes_than_its_row_says_stops_the_list() {
    let mut release = Release::new(&manifest("9", PROGRAM));
    let digest = field(&release.rows[0], "digest").to_string();
    release.store.0.insert(digest.clone(), encode_hex(b"the program AZCI"));
    assert!(release.judge().unwrap_err().contains("the store sent other bytes than sha384:"));
    release.store.0.insert(digest, encode_hex(&[7; 100]));
    assert!(release.judge().unwrap_err().contains("the file is longer than its row says"));
}

#[test]
fn a_file_that_the_store_has_packed_too_is_unpacked_first() {
    let mut release = Release::new(&manifest("9", PROGRAM));
    let digest = field(&release.rows[0], "digest").to_string();
    let packed = zstd::stream::encode_all(PROGRAM, 3).unwrap();
    let row = json!({"name": "azci-tool", "version": "9", "target": "wasm32-wasix", "digest": digest, "size": PROGRAM.len(), "stored_size": packed.len(), "encoding": "zstd", "chunks": 1});
    release.rows.push(row.as_object().unwrap().clone());
    release.store.0.insert(digest, encode_hex(&packed));
    assert_eq!(release.judge().unwrap().files, azci("9"));
}
