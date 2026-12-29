use super::*;

use openpgp::{
    cert::{CertBuilder, CipherSuite},
    parse::stream::{DetachedVerifierBuilder, MessageLayer, MessageStructure, VerificationHelper, VerifierBuilder},
    serialize::SerializeInto,
    KeyHandle,
};

/// A folder of the tests, new for each test.
fn folder(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("gpg-sign-test").join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

/// A key with a secret, for the user id repo@example.org, as the armored text that standard input of --import carries.
fn key_text(suite: CipherSuite, password: Option<&str>) -> (Cert, Vec<u8>) {
    let mut builder = CertBuilder::general_purpose(Some("repo@example.org")).set_cipher_suite(suite);
    if let Some(password) = password {
        builder = builder.set_password(Some(password.into()));
    }
    let (cert, _revocation) = builder.generate().unwrap();
    let text = cert.as_tsk().armored().to_vec().unwrap();
    (cert, text)
}

/// The helper of the verifier: the public key of the test, and a good signature as the one thing that counts.
struct Judge(Cert);

impl VerificationHelper for Judge {
    fn get_certs(&mut self, _ids: &[KeyHandle]) -> Result<Vec<Cert>> {
        Ok(vec![self.0.clone().strip_secret_key_material()])
    }

    fn check(&mut self, structure: MessageStructure) -> Result<()> {
        for layer in structure {
            if let MessageLayer::SignatureGroup { results } = layer {
                if results.iter().any(|r| r.is_ok()) {
                    return Ok(());
                }
            }
        }
        Err(openpgp::anyhow::anyhow!("no good signature"))
    }
}

fn verify_detached(cert: &Cert, signature: &[u8], data: &[u8]) -> Result<()> {
    let policy = StandardPolicy::new();
    let mut verifier = DetachedVerifierBuilder::from_bytes(signature)?.with_policy(&policy, None, Judge(cert.clone()))?;
    let verified = verifier.verify_bytes(data);
    verified
}

fn verify_cleartext(cert: &Cert, signed: &[u8]) -> Result<Vec<u8>> {
    let policy = StandardPolicy::new();
    let mut verifier = VerifierBuilder::from_bytes(signed)?.with_policy(&policy, None, Judge(cert.clone()))?;
    let mut text = Vec::new();
    io::copy(&mut verifier, &mut text)?;
    Ok(text)
}

#[test]
fn the_help_names_the_verbs_and_says_in_one_sentence_what_the_rsa_code_is() {
    let text = help();
    for verb in ["--import", "--detach-sign", "--clearsign", "--export"] {
        assert!(text.contains(verb), "{text}");
    }
    assert_eq!(text.matches("experimental and variable-time").count(), 1, "{text}");
    assert!(text.contains("Ed25519 keys are the default"), "{text}");
    assert!(text.contains("LGPL-2.0-or-later"), "{text}");
    assert!(version_line().contains("sequoia-openpgp 2.6.0"));
    let manifest = include_str!("../Cargo.toml");
    assert!(manifest.contains(&format!("sequoia-openpgp = {{ version = \"={SEQUOIA_VERSION}\"")), "{manifest}");
    assert!(run(&[], &mut io::empty()).unwrap().starts_with("usage: gpg"));
    assert!(run(&strings(&["--version"]), &mut io::empty()).unwrap().starts_with("gpg (azci-gpg-sign 0.1.0"));
}

#[test]
fn the_arguments_of_the_repository_jobs_are_taken() {
    let asked = parse(&strings(&["--batch", "--yes", "--armor", "--detach-sign", "-o", "Release.gpg", "Release"])).unwrap();
    assert_eq!(asked.verb, Some("detach-sign"));
    assert!(asked.armor && asked.yes);
    assert_eq!(asked.output.as_deref(), Some("Release.gpg"));
    assert_eq!(asked.files, ["Release"]);
    assert_eq!(parse(&strings(&["--batch", "--import"])).unwrap().verb, Some("import"));
    assert_eq!(parse(&strings(&["--batch", "--armor", "--export"])).unwrap().verb, Some("export"));
    assert_eq!(parse(&strings(&["--clearsign", "-o", "InRelease", "Release"])).unwrap().verb, Some("clearsign"));
    let why = parse(&strings(&["--decrypt", "x"])).unwrap_err();
    assert!(why.contains("--decrypt") && why.contains("--detach-sign"), "{why}");
    assert!(parse(&strings(&["--import", "--export"])).is_err());
    assert!(parse(&strings(&["-o"])).unwrap_err().contains("takes a value"));
}

#[test]
fn an_ed25519_key_is_imported_signs_detached_and_the_signature_verifies() {
    let (cert, text) = key_text(CipherSuite::Cv25519, None);
    let home = folder("ed25519-detached");
    let said = run(&strings(&["--batch", "--import", "--homedir", home.to_str().unwrap()]), &mut text.as_slice()).unwrap();
    assert!(said.contains(&cert.fingerprint().to_string()) && said.contains("repo@example.org") && said.contains("secret key"), "{said}");
    let release = home.join("Release");
    fs::write(&release, "Origin: azul\nSuite: stable\n").unwrap();
    let out = home.join("Release.gpg");
    let args = strings(&["--batch", "--yes", "--armor", "--detach-sign", "--homedir", home.to_str().unwrap(), "-o", out.to_str().unwrap(), release.to_str().unwrap()]);
    run(&args, &mut io::empty()).unwrap();
    let signature = fs::read(&out).unwrap();
    assert!(String::from_utf8_lossy(&signature).starts_with("-----BEGIN PGP SIGNATURE-----"));
    verify_detached(&cert, &signature, b"Origin: azul\nSuite: stable\n").unwrap();
    assert!(verify_detached(&cert, &signature, b"Origin: azul\nSuite: other\n").is_err());
    // a second run keeps the file only with --yes
    let plain = strings(&["--batch", "--armor", "--detach-sign", "--homedir", home.to_str().unwrap(), "-o", out.to_str().unwrap(), release.to_str().unwrap()]);
    assert!(run(&plain, &mut io::empty()).unwrap_err().contains("--yes replaces it"));
    // the key file of the folder is private
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(home.join(KEYRING)).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[cfg(unix)]
#[test]
fn the_folder_and_the_file_of_the_keys_are_made_private_and_a_wide_old_file_is_replaced() {
    use std::os::unix::fs::PermissionsExt;
    let mode_of = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let (_cert, text) = key_text(CipherSuite::Cv25519, None);
    let base = folder("private-modes");
    // two new levels: both are made with the mode 0700, and a umask can only narrow that
    let home = base.join("one").join("two");
    run(&strings(&["--import", "--homedir", home.to_str().unwrap()]), &mut text.as_slice()).unwrap();
    assert_eq!(mode_of(&home), 0o700);
    assert_eq!(mode_of(home.parent().unwrap()), 0o700);
    assert_eq!(mode_of(&home.join(KEYRING)), 0o600);
    // a half-written file of an earlier run with a wide mode is replaced by a private one
    let part = home.join(format!("{KEYRING}.part"));
    fs::write(&part, b"old").unwrap();
    fs::set_permissions(&part, fs::Permissions::from_mode(0o666)).unwrap();
    run(&strings(&["--import", "--homedir", home.to_str().unwrap()]), &mut text.as_slice()).unwrap();
    assert!(!part.exists());
    assert_eq!(mode_of(&home.join(KEYRING)), 0o600);
}

#[test]
fn the_help_says_what_the_modes_are_and_what_a_wasi_job_does() {
    let text = help();
    assert!(text.contains("mode 0700") && text.contains("mode 0600") && text.contains("WASI"), "{text}");
}

#[test]
fn a_binary_signature_and_the_default_names_of_gpg() {
    let (cert, text) = key_text(CipherSuite::Cv25519, None);
    let home = folder("binary-names");
    let home_text = home.to_str().unwrap().to_string();
    run(&strings(&["--import", "--homedir", &home_text]), &mut text.as_slice()).unwrap();
    let file = home.join("Packages");
    fs::write(&file, b"Package: azul\n").unwrap();
    run(&strings(&["--batch", "--detach-sign", "--homedir", &home_text, file.to_str().unwrap()]), &mut io::empty()).unwrap();
    let binary = fs::read(home.join("Packages.sig")).unwrap();
    assert!(!binary.starts_with(b"-----BEGIN"));
    verify_detached(&cert, &binary, b"Package: azul\n").unwrap();
    run(&strings(&["--batch", "--armor", "--detach-sign", "--homedir", &home_text, file.to_str().unwrap()]), &mut io::empty()).unwrap();
    verify_detached(&cert, &fs::read(home.join("Packages.asc")).unwrap(), b"Package: azul\n").unwrap();
}

#[test]
fn a_cleartext_message_carries_the_text_and_verifies() {
    let (cert, text) = key_text(CipherSuite::Cv25519, None);
    let home = folder("clearsign");
    let home_text = home.to_str().unwrap().to_string();
    run(&strings(&["--import", "--homedir", &home_text]), &mut text.as_slice()).unwrap();
    let release = home.join("Release");
    fs::write(&release, "Origin: azul\nSHA256:\n abc 12 main/binary-amd64/Packages\n").unwrap();
    let out = home.join("InRelease");
    run(&strings(&["--batch", "--yes", "--clearsign", "--homedir", &home_text, "-o", out.to_str().unwrap(), release.to_str().unwrap()]), &mut io::empty()).unwrap();
    let signed = fs::read(&out).unwrap();
    assert!(String::from_utf8_lossy(&signed).starts_with("-----BEGIN PGP SIGNED MESSAGE-----"));
    let plain = verify_cleartext(&cert, &signed).unwrap();
    assert_eq!(String::from_utf8_lossy(&plain).trim_end(), "Origin: azul\nSHA256:\n abc 12 main/binary-amd64/Packages");
    let mut tampered = signed.clone();
    let at = tampered.windows(6).position(|w| w == b"Origin").unwrap();
    tampered[at] = b'X';
    assert!(verify_cleartext(&cert, &tampered).is_err());
}

#[test]
fn the_export_holds_the_public_key_and_no_secret() {
    let (cert, text) = key_text(CipherSuite::Cv25519, None);
    let home = folder("export");
    let home_text = home.to_str().unwrap().to_string();
    assert!(run(&strings(&["--armor", "--export", "--homedir", &home_text]), &mut io::empty()).unwrap_err().contains("no public key"));
    run(&strings(&["--import", "--homedir", &home_text]), &mut text.as_slice()).unwrap();
    let out = home.join("azul-archive-keyring.asc");
    run(&strings(&["--batch", "--armor", "--export", "--homedir", &home_text, "-o", out.to_str().unwrap()]), &mut io::empty()).unwrap();
    let exported = fs::read(&out).unwrap();
    assert!(String::from_utf8_lossy(&exported).starts_with("-----BEGIN PGP PUBLIC KEY BLOCK-----"));
    let parsed = Cert::from_bytes(&exported).unwrap();
    assert_eq!(parsed.fingerprint(), cert.fingerprint());
    assert!(!parsed.is_tsk());
    // a filter that names no key exports no key
    let wrong = strings(&["--armor", "--export", "--homedir", &home_text, "nobody@example.org"]);
    assert!(run(&wrong, &mut io::empty()).unwrap_err().contains("no public key"));
    // a second import of the same key keeps one key in the folder
    run(&strings(&["--import", "--homedir", &home_text]), &mut text.as_slice()).unwrap();
    assert_eq!(read_keyring(&home).unwrap().len(), 1);
}

#[test]
fn an_rsa_key_signs_and_the_signature_verifies() {
    let (cert, text) = key_text(CipherSuite::RSA2k, None);
    let home = folder("rsa");
    let home_text = home.to_str().unwrap().to_string();
    run(&strings(&["--import", "--homedir", &home_text]), &mut text.as_slice()).unwrap();
    let release = home.join("Release");
    fs::write(&release, "Origin: azul\n").unwrap();
    let out = home.join("Release.gpg");
    run(&strings(&["--batch", "--yes", "--armor", "--detach-sign", "--homedir", &home_text, "-o", out.to_str().unwrap(), release.to_str().unwrap()]), &mut io::empty()).unwrap();
    verify_detached(&cert, &fs::read(&out).unwrap(), b"Origin: azul\n").unwrap();
}

/// The code that signs with these keys takes a time that depends on the secret (RUSTSEC-2026-0387), so it is never reached.
#[test]
fn a_key_on_a_nist_curve_or_ed448_is_imported_and_never_signs() {
    for (name, suite) in [("p256", CipherSuite::P256), ("p384", CipherSuite::P384), ("p521", CipherSuite::P521), ("ed448", CipherSuite::Cv448)] {
        let home = folder(&format!("refused-{name}"));
        let (cert, text) = key_text(suite, None);
        import(&home, &text).unwrap();
        let certs = read_keyring(&home).unwrap();
        for said in [detach_sign(&certs, None, b"data", true), clear_sign(&certs, Some("repo@example.org"), b"data")] {
            let why = said.expect_err(name).to_string();
            assert!(why.contains(&cert.fingerprint().to_hex()) && why.contains("take an Ed25519 key"), "{name}: {why}");
        }
        // another key of the folder signs
        let (good, text) = key_text(CipherSuite::Cv25519, None);
        import(&home, &text).unwrap();
        let signature = detach_sign(&read_keyring(&home).unwrap(), None, b"data", true).unwrap();
        verify_detached(&good, &signature, b"data").unwrap();
    }
}

#[test]
fn a_missing_key_and_a_key_with_a_passphrase_name_what_is_missing() {
    let home = folder("missing");
    let home_text = home.to_str().unwrap().to_string();
    let release = home.join("Release");
    fs::write(&release, "x\n").unwrap();
    let sign = strings(&["--batch", "--detach-sign", "--homedir", &home_text, release.to_str().unwrap()]);
    assert!(run(&sign, &mut io::empty()).unwrap_err().contains("no secret key for signing; import one with --import"));
    let (cert, text) = key_text(CipherSuite::Cv25519, Some("passphrase"));
    run(&strings(&["--import", "--homedir", &home_text]), &mut text.as_slice()).unwrap();
    let why = run(&sign, &mut io::empty()).unwrap_err();
    assert!(why.contains(&cert.fingerprint().to_hex()) && why.contains("has a passphrase"), "{why}");
    // a public key alone is imported and does not sign
    let home = folder("public-only");
    let home_text = home.to_str().unwrap().to_string();
    let public = cert.strip_secret_key_material().armored().to_vec().unwrap();
    let said = run(&strings(&["--import", "--homedir", &home_text]), &mut public.as_slice()).unwrap();
    assert!(said.contains("public key"), "{said}");
    let sign = strings(&["--batch", "--detach-sign", "--homedir", &home_text, release.to_str().unwrap()]);
    assert!(run(&sign, &mut io::empty()).unwrap_err().contains("no secret key"));
    // an import of text that holds no key
    assert!(run(&strings(&["--import", "--homedir", &home_text]), &mut "not a key".as_bytes()).is_err());
}

#[test]
fn the_local_user_picks_one_of_two_keys() {
    let (first, first_text) = key_text(CipherSuite::Cv25519, None);
    let (second, second_text) = {
        let (cert, _) = CertBuilder::general_purpose(Some("other@example.org")).generate().unwrap();
        let text = cert.as_tsk().armored().to_vec().unwrap();
        (cert, text)
    };
    let home = folder("two-keys");
    let home_text = home.to_str().unwrap().to_string();
    run(&strings(&["--import", "--homedir", &home_text]), &mut first_text.as_slice()).unwrap();
    run(&strings(&["--import", "--homedir", &home_text]), &mut second_text.as_slice()).unwrap();
    assert_eq!(read_keyring(&home).unwrap().len(), 2);
    let certs = read_keyring(&home).unwrap();
    let signature = detach_sign(&certs, Some("other@example.org"), b"data", true).unwrap();
    verify_detached(&second, &signature, b"data").unwrap();
    assert!(verify_detached(&first, &signature, b"data").is_err());
    let signature = detach_sign(&certs, None, b"data", true).unwrap();
    verify_detached(&first, &signature, b"data").unwrap();
}

#[test]
fn a_relative_path_is_joined_to_the_working_folder_that_bash_sets() {
    use std::ffi::OsStr;
    assert_eq!(join_pwd("Release", Some(OsStr::new("/w"))), PathBuf::from("/w/Release"));
    assert_eq!(join_pwd("dist/Release", Some(OsStr::new("/w/job"))), PathBuf::from("/w/job/dist/Release"));
    assert_eq!(join_pwd("/abs/Release", Some(OsStr::new("/w"))), PathBuf::from("/abs/Release"));
    assert_eq!(join_pwd("-", Some(OsStr::new("/w"))), PathBuf::from("-"));
    assert_eq!(join_pwd("Release", None), PathBuf::from("Release"));
    assert_eq!(join_pwd("Release", Some(OsStr::new("relative"))), PathBuf::from("Release"));
    // this build is not WASI: the path stays as it is
    let here = Place { wasi: false, pwd: Some("/w".into()), gnupghome: None, home: None };
    assert_eq!(here.open_path("Release"), PathBuf::from("Release"));
}

/// The surroundings of a WASI run: `work` is the folder that bash sets in $PWD, and the process itself has another one.
fn wasi_place(work: &Path, gnupghome: Option<&str>, home: Option<&str>) -> Place {
    Place { wasi: true, pwd: Some(work.as_os_str().to_owned()), gnupghome: gnupghome.map(OsString::from), home: home.map(OsString::from) }
}

#[test]
fn a_wasi_run_opens_the_file_names_in_the_working_folder_and_keeps_the_key_filters_as_text() {
    let work = folder("wasi-work");
    let (cert, text) = key_text(CipherSuite::Cv25519, None);
    fs::write(work.join("key.asc"), &text).unwrap();
    fs::write(work.join("Release"), "Origin: azci\n").unwrap();
    let place = wasi_place(&work, None, None);
    let said = |args: &[&str], stdin: &mut dyn Read| run_in(&strings(args), stdin, &place);
    // every file name is relative; the process folder has none of these files
    assert!(!Path::new("key.asc").exists() && !Path::new("Release").exists());
    // --import FILE reads the file and leaves standard input alone
    let said_import = said(&["--batch", "--homedir", "keys", "--import", "key.asc"], &mut io::empty()).unwrap();
    assert!(said_import.contains(&cert.fingerprint().to_string()), "{said_import}");
    assert!(work.join("keys").join(KEYRING).is_file());
    // the signing verbs open FILE and -o in the working folder
    said(&["--batch", "--yes", "--armor", "--detach-sign", "--homedir", "keys", "-o", "Release.gpg", "Release"], &mut io::empty()).unwrap();
    verify_detached(&cert, &fs::read(work.join("Release.gpg")).unwrap(), b"Origin: azci\n").unwrap();
    said(&["--batch", "--yes", "--clearsign", "--homedir", "keys", "-o", "InRelease", "Release"], &mut io::empty()).unwrap();
    assert_eq!(verify_cleartext(&cert, &fs::read(work.join("InRelease")).unwrap()).unwrap(), b"Origin: azci\n");
    // the filter of --export is the key text as it was typed, so a key id and a user id match, and a wrong one matches no key
    let by_id = format!("0x{}", cert.keyid().to_hex());
    let by_fingerprint = cert.fingerprint().to_hex();
    for filter in [by_id.as_str(), "repo@example.org", by_fingerprint.as_str()] {
        said(&["--batch", "--yes", "--armor", "--export", "--homedir", "keys", "-o", "pub.asc", filter], &mut io::empty()).unwrap();
        assert!(fs::read_to_string(work.join("pub.asc")).unwrap().contains("BEGIN PGP PUBLIC KEY BLOCK"));
        fs::remove_file(work.join("pub.asc")).unwrap();
    }
    let why = said(&["--batch", "--armor", "--export", "--homedir", "keys", "-o", "none.asc", "ABCDEF0123456789"], &mut io::empty()).unwrap_err();
    assert!(why.contains("no public key"), "{why}");
    assert!(!work.join("none.asc").exists());
}

#[test]
fn the_two_home_fallbacks_are_opened_in_the_working_folder_of_a_wasi_run() {
    let work = Path::new("/w");
    let asked = parse(&strings(&["--export"])).unwrap();
    let with_home = parse(&strings(&["--export", "--homedir", "own"])).unwrap();
    assert_eq!(wasi_place(work, None, None).home_of(&with_home), PathBuf::from("/w/own"));
    assert_eq!(wasi_place(work, Some("gnupg-home"), Some("/root")).home_of(&asked), PathBuf::from("/w/gnupg-home"));
    assert_eq!(wasi_place(work, Some("/abs/gnupg"), None).home_of(&asked), PathBuf::from("/abs/gnupg"));
    assert_eq!(wasi_place(work, None, Some("/root")).home_of(&asked), PathBuf::from("/root/.gnupg"));
    assert_eq!(wasi_place(work, None, Some("home")).home_of(&asked), PathBuf::from("/w/home/.gnupg"));
    // another target opens the names as they are
    let other = Place { wasi: false, pwd: Some("/w".into()), gnupghome: Some("gnupg-home".into()), home: None };
    assert_eq!(other.home_of(&asked), PathBuf::from("gnupg-home"));
    assert_eq!(other.home_of(&with_home), PathBuf::from("own"));
}

#[test]
fn the_values_of_the_arguments_stay_as_they_were_typed() {
    let asked = parse(&strings(&["--export", "--homedir", "keys", "-o", "pub.asc", "0x1A2B", "repo@example.org"])).unwrap();
    assert_eq!(asked.homedir.as_deref(), Some("keys"));
    assert_eq!(asked.output.as_deref(), Some("pub.asc"));
    assert_eq!(asked.files, ["0x1A2B", "repo@example.org"]);
}

#[test]
fn an_import_reads_the_file_when_one_is_named_and_standard_input_for_a_dash_or_no_file() {
    let (cert, text) = key_text(CipherSuite::Cv25519, None);
    let home = folder("import-file");
    let file = home.join("key.asc");
    fs::write(&file, &text).unwrap();
    let keys = home.join("keys-file");
    let from_file = strings(&["--import", "--homedir", keys.to_str().unwrap(), file.to_str().unwrap()]);
    // standard input holds text that is no key: the file is what is read
    assert!(run(&from_file, &mut "not a key".as_bytes()).unwrap().contains(&cert.fingerprint().to_string()));
    let keys = home.join("keys-dash");
    let from_stdin = strings(&["--import", "--homedir", keys.to_str().unwrap(), "-"]);
    assert!(run(&from_stdin, &mut text.as_slice()).unwrap().contains(&cert.fingerprint().to_string()));
    let why = run(&strings(&["--import", "--homedir", keys.to_str().unwrap(), home.join("missing.asc").to_str().unwrap()]), &mut io::empty()).unwrap_err();
    assert!(why.contains("cannot open") && why.contains("missing.asc"), "{why}");
}

#[test]
fn a_local_user_with_0x_names_the_key_and_a_user_that_matches_no_key_is_named() {
    let (cert, text) = key_text(CipherSuite::Cv25519, None);
    let home = folder("local-user-0x");
    let home_text = home.to_str().unwrap().to_string();
    run(&strings(&["--import", "--homedir", &home_text]), &mut text.as_slice()).unwrap();
    let release = home.join("Release");
    fs::write(&release, "x\n").unwrap();
    for user in [format!("0x{}", cert.keyid().to_hex()), format!("0X{}", cert.fingerprint().to_hex().to_lowercase()), cert.keyid().to_hex()] {
        let out = home.join("Release.asc");
        let args = strings(&["--batch", "--yes", "--armor", "--detach-sign", "--local-user", &user, "--homedir", &home_text, "-o", out.to_str().unwrap(), release.to_str().unwrap()]);
        run(&args, &mut io::empty()).unwrap();
        verify_detached(&cert, &fs::read(&out).unwrap(), b"x\n").unwrap();
    }
    let args = strings(&["--batch", "--detach-sign", "--local-user", "0xFFFFFFFFFFFFFFFF", "--homedir", &home_text, release.to_str().unwrap()]);
    let why = run(&args, &mut io::empty()).unwrap_err();
    assert!(why.contains("no key matches 0xFFFFFFFFFFFFFFFF"), "{why}");
    // a bare 0x names no key at all
    assert!(!names_cert(&cert, "0x"));
    // a key that is in the folder but has no secret is named in another message
    let public_only = folder("local-user-public");
    let public_text = public_only.to_str().unwrap().to_string();
    let public = cert.clone().strip_secret_key_material().armored().to_vec().unwrap();
    run(&strings(&["--import", "--homedir", &public_text]), &mut public.as_slice()).unwrap();
    let args = strings(&["--batch", "--detach-sign", "--local-user", "repo@example.org", "--homedir", &public_text, release.to_str().unwrap()]);
    let why = run(&args, &mut io::empty()).unwrap_err();
    assert!(why.contains("has no secret key for signing"), "{why}");
}

#[test]
fn an_input_over_its_limit_is_named_with_the_limit_and_what_is_at_the_limit_is_read() {
    let small = Cap { bytes: 4, what: "a test input" };
    assert_eq!(read_capped(&mut "abcd".as_bytes(), &small, "standard input").unwrap(), b"abcd");
    let why = read_capped(&mut "abcde".as_bytes(), &small, "standard input").unwrap_err();
    assert!(why.contains("standard input is longer than 4 bytes") && why.contains("a test input"), "{why}");
    // the limits of the three kinds of input
    assert_eq!((KEY_INPUT.bytes, KEY_FILE.bytes, SIGN_INPUT.bytes), (1 << 20, 4 << 20, 256 << 20));
    // a key on standard input over its limit stops the import before any parse
    let home = folder("limits");
    let keys = home.join("keys");
    let args = strings(&["--import", "--homedir", keys.to_str().unwrap()]);
    let why = run(&args, &mut io::repeat(b'a')).unwrap_err();
    assert!(why.contains("longer than 1048576 bytes") && why.contains("a key"), "{why}");
    assert!(!keys.join(KEYRING).exists());
    // a file to sign and a key file over their limits: sparse files of one byte more
    let release = home.join("Release");
    fs::File::create(&release).unwrap().set_len(SIGN_INPUT.bytes + 1).unwrap();
    let args = strings(&["--batch", "--detach-sign", "--homedir", keys.to_str().unwrap(), release.to_str().unwrap()]);
    let why = run(&args, &mut io::empty()).unwrap_err();
    assert!(why.contains("Release is longer than 268435456 bytes") && why.contains("data to sign"), "{why}");
    fs::create_dir_all(&keys).unwrap();
    fs::File::create(keys.join(KEYRING)).unwrap().set_len(KEY_FILE.bytes + 1).unwrap();
    let why = run(&strings(&["--export", "--homedir", keys.to_str().unwrap()]), &mut io::empty()).unwrap_err();
    assert!(why.contains("longer than 4194304 bytes") && why.contains("the key file of the folder"), "{why}");
}
