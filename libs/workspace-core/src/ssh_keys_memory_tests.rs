//! A private key the user pastes, and one the app makes, are kept in the key store and in no file:
//! not in the folder of the keys, not in the temporary folder, not in the saved workspace, not in
//! a problem, not in a debug text. These tests replace the ones of `ssh_keys_tests.rs` that read a
//! pasted key back from a file (the file is gone).

use std::{
    fs,
    path::Path,
};

use azul_storage::testing::TempDir;
use base64::{engine::general_purpose::STANDARD, Engine as _};

use crate::{
    admin_model::{NewServer, ServerRole, Workspace},
    key_store::{load, KeyStore, MemoryKeyStore},
    limits::Limits,
    ssh_keys::{blob_of_line, generate, generate_in_store, import, import_pasted, key_id, Given},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The base64 body of a key text: the part that is the key and nothing else.
fn body_of(pem: &str) -> String {
    pem.lines().filter(|l| !l.starts_with("-----")).collect()
}

/// A piece from the middle of the key text. The start of every OpenSSH key is the same bytes
/// (`openssh-key-v1`), so a search with it finds the key files of the other tests that run at the
/// same time; the middle holds the bytes of this key only.
fn middle_of(body: &str) -> &str {
    &body[body.len() / 2..][..60]
}

/// A key store that refuses everything, like a locked keyring.
struct Locked;

impl KeyStore for Locked {
    fn put(&self, name: &str, _key: &Secret) -> Outcome<()> {
        Err(Words::new("azworkspace-key-store-failed").arg("name", name))
    }
    fn get(&self, name: &str) -> Outcome<Option<Secret>> {
        Err(Words::new("azworkspace-key-store-failed").arg("name", name))
    }
    fn remove(&self, name: &str) -> Outcome<()> {
        Err(Words::new("azworkspace-key-store-failed").arg("name", name))
    }
}

/// Whether any file below `dir` (at most `depth` folders down, files up to 4 MB) holds `needle`.
fn some_file_holds(dir: &Path, needle: &str, depth: u32) -> Option<String> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() && depth > 0 {
            if let Some(found) = some_file_holds(&path, needle, depth - 1) {
                return Some(found);
            }
        } else if kind.is_file() && entry.metadata().is_ok_and(|m| m.len() < 4 * 1024 * 1024) {
            if let Ok(bytes) = fs::read(&path) {
                if bytes.windows(needle.len()).any(|w| w == needle.as_bytes()) {
                    return Some(path.display().to_string());
                }
            }
        }
    }
    None
}

#[test]
fn a_pasted_key_is_kept_in_the_key_store_with_the_last_newline_openssh_wants() {
    let store = MemoryKeyStore::new();
    let pair = generate("pasted").unwrap();
    let pasted = pair.private_pem.trim_end().replace('\n', "\r\n");
    let kept = import_pasted(&store, "my key", Secret::new(&pasted), &Limits::default()).unwrap();
    assert_eq!(kept.label, "my-key");
    assert!(!kept.generated);
    assert_eq!(kept.fingerprint.as_deref(), Some(pair.fingerprint.as_str()));
    assert!(kept.path.is_empty(), "there is no file");
    let name = kept.store_name().unwrap();
    assert_eq!(store.names(), vec![name.clone()]);
    assert!(name.starts_with("azlin-workspace-ssh-my-key-"));
    let in_store = load(&store, &name).unwrap();
    assert_eq!(in_store.expose(), pair.private_pem, "line ends as in a file, and the last newline");
}

#[test]
fn a_pasted_key_that_cannot_be_used_is_refused_with_its_reason_and_the_reason_holds_no_key() {
    let store = MemoryKeyStore::new();
    let pair = generate("x").unwrap();
    let secret_line = pair.private_pem.lines().nth(1).unwrap().to_string();
    let legacy_encrypted = "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,ABCDEF\n\nAAAA\n-----END RSA PRIVATE KEY-----\n";
    let mut encrypted = Vec::new();
    let mut blob = Vec::new();
    for part in [&b"ssh-ed25519"[..], &[7u8; 32][..]] {
        blob.extend_from_slice(&u32::try_from(part.len()).unwrap().to_be_bytes());
        blob.extend_from_slice(part);
    }
    encrypted.extend_from_slice(b"openssh-key-v1\0");
    for part in [&b"aes256-ctr"[..], &b"bcrypt"[..], &[1u8; 24][..]] {
        encrypted.extend_from_slice(&u32::try_from(part.len()).unwrap().to_be_bytes());
        encrypted.extend_from_slice(part);
    }
    encrypted.extend_from_slice(&1u32.to_be_bytes());
    for part in [&blob[..], &[9u8; 128][..]] {
        encrypted.extend_from_slice(&u32::try_from(part.len()).unwrap().to_be_bytes());
        encrypted.extend_from_slice(part);
    }
    let with_passphrase = format!("-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----\n", STANDARD.encode(encrypted));
    let cases = [
        (pair.public_line.clone(), "azworkspace-ssh-key-is-public"),
        ("PuTTY-User-Key-File-3: ssh-ed25519\nEncryption: none\n".to_string(), "azworkspace-ssh-key-putty"),
        (with_passphrase, "azworkspace-ssh-key-passphrase"),
        (legacy_encrypted.to_string(), "azworkspace-ssh-key-passphrase"),
        ("hello, this is not a key".to_string(), "azworkspace-ssh-key-invalid"),
        (String::new(), "azworkspace-ssh-key-invalid"),
        ("-----BEGIN OPENSSH PRIVATE KEY-----\n!!!!\n-----END OPENSSH PRIVATE KEY-----\n".to_string(), "azworkspace-ssh-key-invalid"),
        ("-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----\n".to_string(), "azworkspace-ssh-key-invalid"),
    ];
    for (text, key) in cases {
        let error = import_pasted(&store, "k", Secret::new(&text), &Limits::default()).unwrap_err();
        assert_eq!(error.key, key, "{}", &text[..text.len().min(40)]);
        assert!(!format!("{error:?}").contains(&secret_line));
    }
    assert!(store.names().is_empty(), "a refused key is kept nowhere");
}

#[test]
fn a_pasted_key_over_the_cap_is_refused() {
    let store = MemoryKeyStore::new();
    let small = Limits { key_bytes: 100, ..Limits::default() };
    let pair = generate("x").unwrap();
    let error = import_pasted(&store, "k", Secret::new(&pair.private_pem), &small).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-key-too-big");
    assert!(store.names().is_empty());
    assert!(import_pasted(&store, "k", Secret::new(&pair.private_pem), &Limits::default()).is_ok());
}

#[test]
fn a_key_file_over_the_cap_is_refused() {
    let dir = TempDir::new("ssh-big-file");
    let small = Limits { key_bytes: 100, ..Limits::default() };
    let pair = generate("x").unwrap();
    let file = dir.path().join("big");
    fs::write(&file, &pair.private_pem).unwrap();
    assert_eq!(import(dir.path(), "k", Given::File(&file), &small).unwrap_err().key, "azworkspace-ssh-key-too-big");
    assert!(import(dir.path(), "k", Given::File(&file), &Limits::default()).is_ok());
    let huge = dir.path().join("huge");
    fs::write(&huge, vec![b'a'; 200_000]).unwrap();
    assert_eq!(import(dir.path(), "k", Given::File(&huge), &Limits::default()).unwrap_err().key, "azworkspace-ssh-key-too-big");
}

#[test]
fn a_pasted_key_and_a_made_key_each_get_the_id_of_their_public_half() {
    let store = MemoryKeyStore::new();
    let made = generate_in_store(&store, "mail").unwrap();
    let expected = key_id(&blob_of_line(made.public_line.as_deref().unwrap()).unwrap());
    assert_eq!(made.key_id.as_deref(), Some(expected.as_str()));
    assert!(made.generated);
    let pair = generate("given").unwrap();
    let given = import_pasted(&store, "given", Secret::new(&pair.private_pem), &Limits::default()).unwrap();
    assert_eq!(given.key_id.as_deref(), Some(key_id(&blob_of_line(&pair.public_line).unwrap()).as_str()));
    assert_eq!(store.names().len(), 2);
}

#[test]
fn a_key_made_for_the_app_is_in_the_key_store_and_in_no_file() {
    let store = MemoryKeyStore::new();
    let made = generate_in_store(&store, "Mail server!").unwrap();
    assert_eq!(made.label, "Mail-server-");
    assert!(made.path.is_empty());
    let kept = load(&store, &made.store_name().unwrap()).unwrap();
    assert!(kept.expose().starts_with("-----BEGIN OPENSSH PRIVATE KEY-----\n"));
    assert!(kept.expose().ends_with("-----END OPENSSH PRIVATE KEY-----\n"));
    // the key in the store is the key of the public half the user is shown
    let parsed = crate::ssh_keys::parse_private(kept.expose()).unwrap();
    assert_eq!(parsed.fingerprint, made.fingerprint);
    // the line the user is shown has the comment of the app; the key bytes are the same
    let blob = |line: &Option<String>| blob_of_line(line.as_deref().unwrap()).unwrap();
    assert_eq!(blob(&parsed.public_line), blob(&made.public_line));
    let body = body_of(kept.expose());
    assert!(some_file_holds(&std::env::temp_dir(), middle_of(&body), 3).is_none(), "no file in the temporary folder holds the key");
}

#[test]
fn a_pasted_key_whose_public_half_is_not_known_gets_a_label_of_its_own() {
    let store = MemoryKeyStore::new();
    let text = "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----\n";
    let first = import_pasted(&store, "old", Secret::new(text), &Limits::default()).unwrap();
    let second = import_pasted(&store, "old", Secret::new(text), &Limits::default()).unwrap();
    assert!(first.key_id.is_none() && first.public_line.is_none());
    assert_eq!((first.label.as_str(), second.label.as_str()), ("old", "old-2"), "two keys with one label do not replace each other");
    assert_ne!(first.store_name(), second.store_name());
    assert_eq!(store.names().len(), 2);
}

#[test]
fn a_key_store_that_refuses_is_the_words_of_the_store_and_the_key_is_not_in_them() {
    let pair = generate("x").unwrap();
    let error = import_pasted(&Locked, "k", Secret::new(&pair.private_pem), &Limits::default()).unwrap_err();
    assert_eq!(error.key, "azworkspace-key-store-failed");
    assert!(!format!("{error:?}").contains(&body_of(&pair.private_pem)[..40]));
    let error = generate_in_store(&Locked, "k").unwrap_err();
    assert_eq!(error.key, "azworkspace-key-store-failed");
}

#[test]
fn no_file_and_no_saved_text_and_no_debug_text_ever_holds_a_pasted_or_made_key() {
    // the folders the app writes to: its key folder, the workspace folder, the temporary folder, and
    // the folder the test runs in
    let work = TempDir::new("paste-scan");
    let keys = work.path().join("keys");
    let store = MemoryKeyStore::new();
    let pair = generate("scan").unwrap();
    let pasted = pair.private_pem.replace('\n', "\r\n");
    let kept = import_pasted(&store, "scan", Secret::new(&pasted), &Limits::default()).unwrap();
    let made = generate_in_store(&store, "made").unwrap();
    let made_body = body_of(load(&store, &made.store_name().unwrap()).unwrap().expose());
    let pasted_body = body_of(&pair.private_pem);

    // a workspace with both keys on servers, as the app saves it
    let mut workspace = Workspace::default();
    for (name, key) in [("one", kept.clone()), ("two", made.clone())] {
        let added = workspace
            .add_server(NewServer { name: name.to_string(), host: format!("{name}.example.org"), port: 22, user: "root".to_string(), roles: vec![ServerRole::Mail] }, &Limits::default())
            .unwrap();
        workspace.server_mut(&added.id).unwrap().key = Some(key);
    }
    let saved = serde_json::to_string_pretty(&workspace).unwrap();
    for body in [&pasted_body, &made_body] {
        let piece = middle_of(body);
        assert!(!saved.contains(piece), "the saved workspace holds no key");
        assert!(!saved.contains("PRIVATE KEY"));
        assert!(some_file_holds(work.path(), piece, 4).is_none(), "no file in the workspace folder");
        assert!(some_file_holds(&std::env::temp_dir(), piece, 3).is_none(), "no file in the temporary folder");
        assert!(some_file_holds(Path::new("."), piece, 3).is_none(), "no file in the folder the program runs in");
        for text in [format!("{kept:?}"), format!("{made:?}"), format!("{workspace:?}"), format!("{store:?}"), format!("{:?}", load(&store, &kept.store_name().unwrap()).unwrap())] {
            assert!(!text.contains(piece), "no debug text holds the key");
        }
    }
    assert!(!keys.exists(), "the key folder was never made");
    // the key is still what was pasted, in the store
    assert_eq!(load(&store, &kept.store_name().unwrap()).unwrap().expose(), pair.private_pem);
}
