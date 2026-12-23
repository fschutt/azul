//! SSH keys: made, pasted and chosen; refused with a reason; never copied when chosen; never in a
//! problem. The made key is also read by the real `ssh-keygen` when the machine has it.

#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use std::{fs, process::Command};

use azul_storage::testing::TempDir;
use base64::{engine::general_purpose::STANDARD, Engine as _};

use crate::{
    limits::Limits,
    ssh_keys::{
        blob_of_line, clean_label, fingerprint, fingerprint_of_line, fingerprint_sha384, generate, generate_and_store, import, key_id, parse_private, Given,
    },
};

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
        leave_out(Needs::SshKeygen, "ssh-keygen does not start");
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


/// S653: the folder of a private key is `rwx------` all the way up from where it is made.
#[cfg(unix)]
#[test]
fn a_private_key_file_is_0600_in_folders_of_0700_under_umask_002() {
    use azul_storage::testing::{mode_bits, under_umask_002};

    use crate::ssh_keys::write_private_file;

    under_umask_002(
        module_path!(),
        "a_private_key_file_is_0600_in_folders_of_0700_under_umask_002",
        |base| {
            let dir = base.join("share").join("keys");
            let path = write_private_file(&dir, "id", "key", b"secret").unwrap();
            assert_eq!(mode_bits(&path), 0o600, "the key file");
            assert_eq!(mode_bits(&dir), 0o700, "the key folder");
            assert_eq!(mode_bits(dir.parent().unwrap()), 0o700, "the folder above it");
        },
    );
}
