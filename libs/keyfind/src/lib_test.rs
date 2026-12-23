//! The fixtures are the headers of the formats only: no key material is needed to find a key.

use crate::{name_hint, scan, Hit, Kind, Limits, NameHint};

const PLAIN_OPENSSH: &str = "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAAB";
const ENCRYPTED_OPENSSH: &str = "b3BlbnNzaC1rZXktdjEAAAAACmFlczI1Ni1jdHIAAAAGYmNyeXB0AAAABnh4eHh4eAAAAAE=";

fn openssh(body: &str) -> String {
    format!("-----BEGIN OPENSSH PRIVATE KEY-----\n{body}\nAAAA\n-----END OPENSSH PRIVATE KEY-----\n")
}

fn hits(text: &str) -> Vec<Hit> {
    scan(text.as_bytes(), &Limits::default()).hits
}

#[test]
fn openssh_keys_say_whether_they_have_a_passphrase() {
    assert_eq!(hits(&openssh(PLAIN_OPENSSH)), vec![Hit { kind: Kind::OpenSsh, line: 1, encrypted: Some(false), has_body: true }]);
    assert_eq!(hits(&openssh(ENCRYPTED_OPENSSH)), vec![Hit { kind: Kind::OpenSsh, line: 1, encrypted: Some(true), has_body: true }]);
    // a body cut off before the cipher: found, but the scan cannot tell
    assert_eq!(hits("x\n-----BEGIN OPENSSH PRIVATE KEY-----\nb3Bl\n")[0], Hit { kind: Kind::OpenSsh, line: 2, encrypted: None, has_body: false });
}

#[test]
fn pem_pkcs8_putty_and_pgp_are_found() {
    let text = "-----BEGIN RSA PRIVATE KEY-----\nMIIE\n-----END RSA PRIVATE KEY-----\n\
                -----BEGIN EC PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,00\n\nMHc\n-----END EC PRIVATE KEY-----\n\
                -----BEGIN PRIVATE KEY-----\nMC4\n-----END PRIVATE KEY-----\n\
                -----BEGIN ENCRYPTED PRIVATE KEY-----\nMIIF\n-----END ENCRYPTED PRIVATE KEY-----\n\
                PuTTY-User-Key-File-3: ssh-ed25519\nEncryption: none\nComment: x\n\
                PuTTY-User-Key-File-2: ssh-rsa\nEncryption: aes256-cbc\n\
                -----BEGIN PGP PRIVATE KEY BLOCK-----\n";
    let found: Vec<(Kind, Option<bool>)> = hits(text).into_iter().map(|h| (h.kind, h.encrypted)).collect();
    assert_eq!(
        found,
        vec![
            (Kind::Pem("RSA".to_string()), Some(false)),
            (Kind::Pem("EC".to_string()), Some(true)),
            (Kind::Pkcs8, Some(false)),
            (Kind::Pkcs8, Some(true)),
            (Kind::Putty, Some(false)),
            (Kind::Putty, Some(true)),
            (Kind::Pgp, None),
        ]
    );
}

#[test]
fn a_key_inside_a_json_string_is_found() {
    let text = format!("{{\"deploy_key\": \"-----BEGIN OPENSSH PRIVATE KEY-----\\n{PLAIN_OPENSSH}\\nAAAA\\n-----END OPENSSH PRIVATE KEY-----\\n\"}}");
    assert_eq!(hits(&text), vec![Hit { kind: Kind::OpenSsh, line: 1, encrypted: Some(false), has_body: true }]);
    let rsa = "key: \"-----BEGIN RSA PRIVATE KEY-----\\nProc-Type: 4,ENCRYPTED\\nMII\"";
    assert_eq!(hits(rsa)[0].encrypted, Some(true));
}

/// The lines of phpseclib and of the scripts that check an answer: they name the marker and hold no key.
#[test]
fn a_marker_in_a_comment_or_in_code_has_no_key_behind_it() {
    let body = "Ab3+".repeat(16);
    let has = |text: &str| hits(text).iter().map(|hit| hit.has_body).collect::<Vec<_>>();
    for code in [
        " * -----BEGIN ENCRYPTED PRIVATE KEY-----\n * -----BEGIN PRIVATE KEY-----\n * -----BEGIN PUBLIC KEY-----\n *\n * Analogous to ssh-keygen's pkcs8 format (as specified by -m), https://github.com/phpseclib/phpseclib/blob/master/README\n",
        "return \"-----BEGIN OPENSSH PRIVATE KEY-----\\n\" . chunk_split(Strings::base64_encode($key), 70, \"\\n\") . \"-----END OPENSSH PRIVATE KEY-----\\n\";\n",
        "if (text.includes('-----BEGIN RSA PRIVATE KEY-----')) { throw new Error('getEncryptedPrivateKeyInformationFromTheServer') }\n",
        "-----BEGIN PRIVATE KEY-----\n...\n-----END PRIVATE KEY-----\n",
    ] {
        assert!(has(code).iter().all(|has| !has) && !has(code).is_empty(), "{code}");
    }
    let lines = body.as_bytes().chunks(20).map(|line| String::from_utf8_lossy(line).into_owned()).collect::<Vec<_>>();
    for key in [
        format!("-----BEGIN PRIVATE KEY-----\n{body}\n-----END PRIVATE KEY-----\n"),
        format!("-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,00\n\n{body}\n"),
        format!("$key = '-----BEGIN EC PRIVATE KEY-----' . \"\\n\" .\n  '{body}' . \"\\n\" .\n"),
        format!("{{\"key\": \"-----BEGIN PRIVATE KEY-----\\n{body}\\n-----END PRIVATE KEY-----\\n\"}}"),
        format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", lines.join("\n")),
        "PuTTY-User-Key-File-3: ssh-ed25519\nEncryption: none\n".to_string(),
    ] {
        assert_eq!(has(&key), [true], "{key}");
    }
}

/// Each marker of a line counts for itself: what stands before it hides no key.
#[test]
fn a_key_after_another_marker_of_the_same_line_is_found() {
    let body = "Ab3+".repeat(16);
    let found = |text: &str| hits(text).iter().any(|hit| hit.has_body);
    for label in ["", "RSA ", "EC ", "OPENSSH ", "ENCRYPTED COSIGN "] {
        let key = format!("-----BEGIN {label}PRIVATE KEY-----\\n{body}\\n-----END {label}PRIVATE KEY-----");
        assert!(found(&format!("{{\"cert\":\"-----BEGIN CERTIFICATE-----\\nMIIB\\n-----END CERTIFICATE-----\",\"key\":\"{key}\"}}")), "{label}");
        let code = format!("k.startsWith(\"-----BEGIN {label}PRIVATE KEY-----\")&&k.endsWith(\"-----END {label}PRIVATE KEY-----\")");
        assert!(!found(&code) && found(&format!("{code};var d=\"{key}\";")), "{label}");
    }
    let slashes = "Ab3\\/".repeat(16);
    assert!(found(&format!("{{\"key\":\"-----BEGIN PRIVATE KEY-----\\n{slashes}\\n-----END PRIVATE KEY-----\"}}")), "json_encode of PHP");
}

#[test]
fn public_keys_and_certificates_are_no_hits() {
    let text = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIK3Fq9vL2mN8xP1rT5wZ7cB4hJ6dY0sA9Xc2uE1vW5nM a@b\n\
                -----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n-----BEGIN PUBLIC KEY-----\nMCow\n";
    assert!(hits(text).is_empty());
}

#[test]
fn the_caps_hold_and_say_so() {
    let many = openssh(PLAIN_OPENSSH).repeat(5);
    let capped = scan(many.as_bytes(), &Limits { max_bytes: 1 << 20, max_hits: 3 });
    assert_eq!((capped.hits.len(), capped.truncated), (3, true));
    let cut = scan(many.as_bytes(), &Limits { max_bytes: 10, max_hits: 64 });
    assert!(cut.truncated && cut.hits.is_empty());
    // bytes that are no text do not stop the scan
    let mut binary = vec![0xff, 0xfe, 0x00, b'\n'];
    binary.extend_from_slice(openssh(PLAIN_OPENSSH).as_bytes());
    assert_eq!(scan(&binary, &Limits::default()).hits.len(), 1);
}

#[test]
fn a_hit_holds_no_byte_of_the_key() {
    let shown = format!("{:?}", hits(&openssh(PLAIN_OPENSSH)));
    assert!(!shown.contains("b3Bl") && !shown.contains("AAAA"));
}

#[test]
fn file_names_that_hold_keys() {
    assert_eq!(name_hint("/home/a/.ssh/id_ed25519"), Some(NameHint::SshDefault));
    assert_eq!(name_hint("C:\\Users\\a\\.ssh\\id_rsa"), Some(NameHint::SshDefault));
    assert_eq!(name_hint("deploy/server.PEM"), Some(NameHint::KeyFile));
    assert_eq!(name_hint("putty.ppk"), Some(NameHint::Putty));
    assert_eq!(name_hint("/home/a/.ssh/id_ed25519.pub"), None);
    assert_eq!(name_hint("README.md"), None);
}
