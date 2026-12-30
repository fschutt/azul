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

/// The files of our own build of the mail server, by the target of their rows.
static MAIL_FILES: [(&str, &[u8]); 3] =
    [("server-x86_64-unknown-linux-musl", b"our server"), ("tool-x86_64-unknown-linux-musl", b"the tool"), ("source", b"the source of our server")];

/// The list of the mail server as `libs/azci-tools/stalwart/make-list.sh` writes it, with the lines for one CPU. The server is there twice:
/// the download of the Stalwart project, then our own build.
fn mail_list(serial: &str) -> String {
    let named = |data: &[u8]| format!("{} {}", encode_hex(&azul_crypto::hash::sha256_parts(&[data])), data.len());
    let [(_, server), (_, tool), (_, source)] = MAIL_FILES;
    let (project, store) = ("https://github.com/stalwartlabs", "https://tools.azlin.io/install/stalwart/stalwart");
    let lines = [
        format!("azlin-mail-server 1\nprogram stalwart\nserial {serial}\nissued 1\nversion v1.4.0\ntool v2.0.1"),
        format!("file server {TARGET} {} {project}/stalwart/releases/download/v1.4.0/x.tar.gz", named(b"the server of the project")),
        format!("file server {TARGET} {} {store}-server-x86_64-linux", named(server)),
        format!("file tool {TARGET} {} {project}/cli/releases/download/v2.0.1/x.tar.xz {store}-tool-x86_64-linux", named(tool)),
        format!("source {} {store}-source", named(source)),
        "hole GHSA-aaaa-bbbb-cccc high - 1.4.1\n".to_string(),
    ];
    lines.join("\n")
}

impl Release {
    fn new(manifest: &str) -> Release {
        Release::of("azci", &[(TARGET, PROGRAM)], manifest)
    }

    fn of(program: &str, files: &[(&str, &[u8])], manifest: &str) -> Release {
        let key = Signing::generate().unwrap();
        let signature = cache_trust::seal_pool_list(key.signing_keys(), manifest.as_bytes()).unwrap();
        let mut made = Release { store: Memory(BTreeMap::new()), rows: Vec::new(), key };
        for (target, data) in files {
            made.add(program, target, data);
        }
        let install = format!("{program}-install");
        made.add(&install, "manifest", manifest.as_bytes());
        made.add(&install, "manifest.sig", &signature);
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
    assert!(why.contains("azci 9 (x86_64-unknown-linux-musl): the signed manifest of this version names another file for this target"), "{why}");
    let why = Release::new(&manifest("8", PROGRAM)).judge().unwrap_err();
    assert!(why.contains("it is not the manifest of serial 9"), "{why}");
}

/// A row for ARM that points at the signed file for x86-64: the bytes are signed, and for that computer they are the wrong ones.
#[test]
fn a_row_that_points_at_the_signed_file_of_another_processor_stops_the_list() {
    const ARM: &str = "aarch64-unknown-linux-musl";
    let line = |platform: &str, data: &[u8]| format!("file {platform} azci-{platform} {} {}\n", encode_hex(&azul_crypto::hash::sha256_parts(&[data])), data.len());
    let text = manifest("9", PROGRAM) + &line("aarch64-linux", b"the program for ARM");
    let good = Release::of("azci", &[(TARGET, PROGRAM), (ARM, b"the program for ARM")], &text);
    assert_eq!(good.judge().unwrap().files.len(), 2);
    let why = Release::of("azci", &[(TARGET, PROGRAM), (ARM, PROGRAM)], &text).judge().unwrap_err();
    assert_eq!(why, "azci 9 (aarch64-unknown-linux-musl): the signed manifest of this version names another file for this target");
    let why = Release::of("azci", &[(TARGET, PROGRAM), (ARM, PROGRAM)], &manifest("9", PROGRAM)).judge().unwrap_err();
    assert_eq!(why, "azci 9 (aarch64-unknown-linux-musl): the signed manifest of this version names no file for this target");
    let twice = manifest("9", PROGRAM) + &line("x86_64-linux", b"another one");
    assert_eq!(Release::new(&twice).judge().unwrap_err(), "the manifest of azci 9: it names two files for x86_64-unknown-linux-musl");
}

/// The download Worker finds the row of a file with its own table.
#[test]
fn the_targets_are_those_of_the_download_worker() {
    let table = include_str!("../../azci-tools/worker/install-names.mjs").split_once("const TARGETS = {\n").unwrap().1.split_once("\n};").unwrap().0;
    let rows: Vec<Vec<&str>> = table.lines().filter(|line| line.contains(": ")).filter(|line| !line.trim().starts_with("//")).map(|line| line.split('"').collect()).collect();
    assert!(rows.len() > 15, "{rows:?}");
    for row in rows {
        assert_eq!(target_of(row[1], None), row[3]);
    }
    assert_eq!(target_of("x86_64-linux", Some("x86-64-v3")), "x86_64-unknown-linux-musl-x86-64-v3");
}

#[test]
fn our_own_build_of_the_mail_server_gets_no_line_because_its_signed_list_names_each_file() {
    let mut release = Release::of("stalwart", &MAIL_FILES, &mail_list("9"));
    let files: BTreeSet<Key> = release.rows.iter().filter(|row| field(row, "name") == "stalwart").map(key).collect();
    assert_eq!(files.len(), MAIL_FILES.len());
    release.add("bash", "wasm32-wasix", b"a tool");
    let released = release.judge().unwrap();
    assert_eq!(released, Released { files, without_manifest: BTreeSet::new() });
    let list = tools_list::build(&release.rows, &[], &released.files, 7, 100).unwrap();
    assert_eq!(list.tools.iter().map(|tool| tool.name.as_str()).collect::<Vec<_>>(), ["bash"]);
}

#[test]
fn a_file_that_the_list_of_the_mail_server_does_not_name_stops_the_list() {
    let without_source: String = mail_list("9").lines().filter(|line| !line.starts_with("source ")).map(|line| format!("{line}\n")).collect();
    let why = Release::of("stalwart", &MAIL_FILES, &without_source).judge().unwrap_err();
    assert_eq!(why, "stalwart 9 (source): the signed manifest of this version names no file for this target");
    let why = Release::of("stalwart", &MAIL_FILES, &mail_list("8")).judge().unwrap_err();
    assert_eq!(why, "the manifest of stalwart 9: it is not the manifest of serial 9");
}

#[test]
fn a_line_that_cannot_be_read_and_a_text_of_another_kind_stop_the_list() {
    let judge = |text: String| Release::of("stalwart", &MAIL_FILES, &text).judge().unwrap_err();
    assert_eq!(judge(mail_list("9") + "source abc\n"), "the manifest of stalwart 9: this line cannot be read: source abc");
    assert_eq!(judge(mail_list("9") + "file server abc\n"), "the manifest of stalwart 9: this line cannot be read: file server abc");
    let why = judge(mail_list("9").replace("azlin-mail-server 1", "azlin-mail-server 2"));
    assert_eq!(why, "the manifest of stalwart 9: the first line of the manifest is `azlin-mail-server 2`, and `azlin-install-manifest 1` or `azlin-install-manifest 2` or `azlin-mail-server 1` belongs there");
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
