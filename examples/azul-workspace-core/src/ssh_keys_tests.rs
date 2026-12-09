//! SSH keys: made, pasted and chosen; refused with a reason; never copied when chosen; never in a
//! problem. The made key is also read by the real `ssh-keygen` when the machine has it.

use std::{fs, process::Command};

use azul_storage::testing::TempDir;
use base64::{engine::general_purpose::STANDARD, Engine as _};

use crate::{
    limits::Limits,
    ssh_keys::{
        blob_of_line, clean_label, fingerprint, fingerprint_of_line, fingerprint_sha384, generate, generate_and_store, import, key_id, parse_private, Given,
    },
};

fn push(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&u32::try_from(bytes.len()).unwrap().to_be_bytes());
    out.extend_from_slice(bytes);
}

/// A key file of the OpenSSH format with a passphrase: the cipher is named, the rest is noise.
fn encrypted_openssh_key() -> String {
    let mut blob = Vec::new();
    push(&mut blob, b"ssh-ed25519");
    push(&mut blob, &[7u8; 32]);
    let mut outer = b"openssh-key-v1\0".to_vec();
    push(&mut outer, b"aes256-ctr");
    push(&mut outer, b"bcrypt");
    push(&mut outer, &[1u8; 24]);
    outer.extend_from_slice(&1u32.to_be_bytes());
    push(&mut outer, &blob);
    push(&mut outer, &[9u8; 128]);
    format!("-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----\n", STANDARD.encode(outer))
}

#[test]
fn a_made_key_reads_back_as_the_same_key() {
    let pair = generate("azlin-workspace").unwrap();
    assert!(pair.private_pem.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----\n"));
    assert!(pair.private_pem.ends_with("-----END OPENSSH PRIVATE KEY-----\n"));
    assert!(pair.private_pem.lines().all(|l| l.len() <= 70 || l.starts_with("-----")));
    let parsed = parse_private(&pair.private_pem).unwrap();
    assert_eq!(parsed.algorithm, "ssh-ed25519");
    assert_eq!(parsed.public_line.as_deref(), Some(pair.public_line.trim_end_matches(" azlin-workspace")));
    assert_eq!(parsed.fingerprint.as_deref(), Some(pair.fingerprint.as_str()));
    assert!(pair.public_line.ends_with(" azlin-workspace"));
    assert_eq!(fingerprint_of_line(&pair.public_line).unwrap(), pair.fingerprint);
    assert!(pair.fingerprint.starts_with("SHA256:") && !pair.fingerprint.ends_with('='));
}

#[test]
fn two_made_keys_differ() {
    let a = generate("x").unwrap();
    let b = generate("x").unwrap();
    assert_ne!(a.public_line, b.public_line);
    assert_ne!(a.private_pem, b.private_pem);
}

#[test]
fn the_debug_text_of_a_made_key_has_no_private_key() {
    let pair = generate("x").unwrap();
    let shown = format!("{pair:?}");
    assert!(!shown.contains("BEGIN OPENSSH"));
    let body = pair.private_pem.lines().nth(1).unwrap();
    assert!(!shown.contains(body));
}

#[test]
fn the_real_ssh_keygen_reads_a_made_key_and_agrees_on_its_fingerprint() {
    let dir = TempDir::new("ssh-keygen");
    let stored = generate_and_store(dir.path(), "check").unwrap();
    let Ok(listed) = Command::new("ssh-keygen").args(["-l", "-f", stored.path.as_str()]).output() else {
        // this machine has no OpenSSH client: the runner has one and runs this check
        return;
    };
    assert!(listed.status.success(), "{}", String::from_utf8_lossy(&listed.stderr));
    let text = String::from_utf8_lossy(&listed.stdout);
    assert!(text.contains(stored.fingerprint.as_deref().unwrap()), "{text}");
    let public = Command::new("ssh-keygen").args(["-y", "-f", stored.path.as_str()]).output().unwrap();
    assert!(public.status.success());
    let theirs = String::from_utf8_lossy(&public.stdout);
    let ours = stored.public_line.as_deref().unwrap();
    assert_eq!(theirs.split_whitespace().take(2).collect::<Vec<_>>(), ours.split_whitespace().take(2).collect::<Vec<_>>());
}

#[test]
fn a_stored_key_is_a_file_only_its_owner_reads_with_the_public_half_beside_it() {
    let dir = TempDir::new("ssh-store");
    let keys = dir.path().join("keys");
    let stored = generate_and_store(&keys, "Mail server!").unwrap();
    assert_eq!(stored.label, "Mail-server-");
    assert!(stored.generated);
    assert_eq!(stored.algorithm, "ssh-ed25519");
    assert!(stored.path.starts_with(keys.to_str().unwrap()));
    assert!(fs::read_to_string(&stored.path).unwrap().contains("BEGIN OPENSSH PRIVATE KEY"));
    let public = fs::read_to_string(format!("{}.pub", stored.path)).unwrap();
    assert_eq!(public.trim(), stored.public_line.as_deref().unwrap());
    assert!(!format!("{stored:?}").contains("BEGIN OPENSSH"), "the saved record holds a path, not the key");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&stored.path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(&keys).unwrap().permissions().mode() & 0o777, 0o700);
    }
}

#[test]
fn a_second_key_with_the_same_label_never_overwrites_the_first() {
    let dir = TempDir::new("ssh-twice");
    let first = generate_and_store(dir.path(), "same").unwrap();
    let before = fs::read(&first.path).unwrap();
    let second = generate_and_store(dir.path(), "same").unwrap();
    assert_ne!(first.path, second.path);
    assert_eq!(fs::read(&first.path).unwrap(), before);
}

#[test]
fn a_pasted_key_is_written_to_a_file_of_its_own_with_the_last_newline_openssh_wants() {
    let dir = TempDir::new("ssh-paste");
    let pair = generate("pasted").unwrap();
    let pasted = pair.private_pem.trim_end().replace('\n', "\r\n");
    let kept = import(dir.path(), "my key", Given::Pasted(&pasted), &Limits::default()).unwrap();
    assert_eq!(kept.label, "my-key");
    assert!(!kept.generated);
    assert_eq!(kept.fingerprint.as_deref(), Some(pair.fingerprint.as_str()));
    let written = fs::read_to_string(&kept.path).unwrap();
    assert_eq!(written, pair.private_pem);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&kept.path).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn a_chosen_key_file_is_used_where_it_lies_and_is_not_copied() {
    let dir = TempDir::new("ssh-file");
    let theirs = dir.path().join("id_ed25519");
    let pair = generate("theirs").unwrap();
    fs::write(&theirs, &pair.private_pem).unwrap();
    let keys = dir.path().join("keys");
    let kept = import(&keys, "theirs", Given::File(&theirs), &Limits::default()).unwrap();
    assert_eq!(kept.path, theirs.to_string_lossy());
    assert!(!keys.exists(), "nothing was written to the key folder");
}

#[test]
fn a_key_that_cannot_be_used_is_refused_with_its_reason_and_the_reason_holds_no_key() {
    let dir = TempDir::new("ssh-refuse");
    let pair = generate("x").unwrap();
    let secret_line = pair.private_pem.lines().nth(1).unwrap().to_string();
    let legacy_encrypted = "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,ABCDEF\n\nAAAA\n-----END RSA PRIVATE KEY-----\n";
    let cases = [
        (pair.public_line.clone(), "azworkspace-ssh-key-is-public"),
        ("PuTTY-User-Key-File-3: ssh-ed25519\nEncryption: none\n".to_string(), "azworkspace-ssh-key-putty"),
        (encrypted_openssh_key(), "azworkspace-ssh-key-passphrase"),
        (legacy_encrypted.to_string(), "azworkspace-ssh-key-passphrase"),
        ("hello, this is not a key".to_string(), "azworkspace-ssh-key-invalid"),
        (String::new(), "azworkspace-ssh-key-invalid"),
        ("-----BEGIN OPENSSH PRIVATE KEY-----\n!!!!\n-----END OPENSSH PRIVATE KEY-----\n".to_string(), "azworkspace-ssh-key-invalid"),
        ("-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----\n".to_string(), "azworkspace-ssh-key-invalid"),
    ];
    for (text, key) in cases {
        let error = import(dir.path(), "k", Given::Pasted(&text), &Limits::default()).unwrap_err();
        assert_eq!(error.key, key, "{}", &text[..text.len().min(40)]);
        assert!(!format!("{error:?}").contains(&secret_line));
    }
    assert!(fs::read_dir(dir.path()).unwrap().next().is_none(), "a refused key leaves no file");
}

#[test]
fn a_key_over_the_cap_is_refused_pasted_or_as_a_file() {
    let dir = TempDir::new("ssh-big");
    let small = Limits { key_bytes: 100, ..Limits::default() };
    let pair = generate("x").unwrap();
    assert_eq!(import(dir.path(), "k", Given::Pasted(&pair.private_pem), &small).unwrap_err().key, "azworkspace-ssh-key-too-big");
    let file = dir.path().join("big");
    fs::write(&file, &pair.private_pem).unwrap();
    assert_eq!(import(dir.path(), "k", Given::File(&file), &small).unwrap_err().key, "azworkspace-ssh-key-too-big");
    assert!(import(dir.path(), "k", Given::File(&file), &Limits::default()).is_ok());
    let huge = dir.path().join("huge");
    fs::write(&huge, vec![b'a'; 200_000]).unwrap();
    assert_eq!(import(dir.path(), "k", Given::File(&huge), &Limits::default()).unwrap_err().key, "azworkspace-ssh-key-too-big");
}

#[test]
fn a_file_that_is_not_there_or_not_text_is_refused() {
    let dir = TempDir::new("ssh-gone");
    let gone = dir.path().join("nothing");
    let error = import(dir.path(), "k", Given::File(&gone), &Limits::default()).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-key-unreadable");
    let binary = dir.path().join("binary");
    fs::write(&binary, [0xff, 0xfe, 0x00, 0x80]).unwrap();
    assert_eq!(import(dir.path(), "k", Given::File(&binary), &Limits::default()).unwrap_err().key, "azworkspace-ssh-key-invalid");
}

#[test]
fn an_old_style_key_without_a_passphrase_is_taken_without_a_public_half() {
    let text = "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----\n";
    let parsed = parse_private(text).unwrap();
    assert_eq!(parsed.algorithm, "rsa");
    assert_eq!((parsed.public_line, parsed.fingerprint), (None, None));
    let pkcs8 = parse_private("-----BEGIN PRIVATE KEY-----\nMC4CAQAw\n-----END PRIVATE KEY-----\n").unwrap();
    assert_eq!(pkcs8.algorithm, "pkcs#8");
}

#[test]
fn the_fingerprint_of_a_known_hosts_line_and_of_a_bare_key_agree() {
    let pair = generate("x").unwrap();
    let blob = STANDARD.decode(pair.public_line.split_whitespace().nth(1).unwrap()).unwrap();
    let line = format!("[mail.example.org]:2222 {}", pair.public_line);
    assert_eq!(fingerprint_of_line(&line).unwrap(), fingerprint(&blob));
    for bad in ["", "# a comment", "host ssh-ed25519", "host ssh-ed25519 ***not-base64***"] {
        assert_eq!(fingerprint_of_line(bad).unwrap_err().key, "azworkspace-ssh-key-invalid", "{bad:?}");
    }
}

#[test]
fn a_label_becomes_a_file_name() {
    assert_eq!(clean_label(" My Server / 1 "), "My-Server---1");
    assert_eq!(clean_label(""), "key");
    assert_eq!(clean_label(&"a".repeat(100)).len(), 40);
    assert_eq!(clean_label("../../etc"), "------etc");
}

#[test]
fn a_key_has_a_second_fingerprint_and_an_id_from_the_sha_384_of_its_public_part() {
    let pair = generate("t").unwrap();
    let blob = blob_of_line(&pair.public_line).unwrap();
    let second = fingerprint_sha384(&blob);
    assert!(second.starts_with("SHA384:"));
    assert_eq!(second.len(), "SHA384:".len() + 64, "48 bytes in base64 without padding");
    let id = key_id(&blob);
    assert_eq!(id.len(), 32);
    assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(key_id(&blob), id, "the same key gives the same id");
    assert_ne!(key_id(&blob_of_line(&generate("t").unwrap().public_line).unwrap()), id);
}

#[test]
fn a_stored_key_keeps_its_id_and_a_given_key_gets_one_too() {
    let dir = TempDir::new("keys-id");
    let made = generate_and_store(dir.path(), "mail").unwrap();
    let expected = key_id(&blob_of_line(made.public_line.as_deref().unwrap()).unwrap());
    assert_eq!(made.key_id.as_deref(), Some(expected.as_str()));
    let pair = generate("given").unwrap();
    let given = import(dir.path(), "given", Given::Pasted(&pair.private_pem), &Limits::default()).unwrap();
    assert_eq!(given.key_id.as_deref(), Some(key_id(&blob_of_line(&pair.public_line).unwrap()).as_str()));
}
