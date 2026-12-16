//! `keygen`, `login`, `logout` and `whoami`: the keys and the login of a computer without a browser.

use std::fs;

use crate::{
    tools::keys::{load_recipient, load_secret},
    tools_harness::{mode_of, FailingOpener, World, NOW},
};

#[test]
fn keygen_writes_a_secret_and_a_public_key_that_belong_together() {
    let mut w = World::bare("login-keygen");
    let dir = w.path("keys");
    let dir_arg = dir.display().to_string();
    let out = w.run(&["keygen", "backups", "--dir", &dir_arg], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    let text = out.out();
    assert!(text.contains("backups.key") && text.contains("backups.pub"), "{text}");
    assert!(text.contains("Keep the secret key off the servers"), "{text}");

    let secret_path = dir.join("backups.key");
    let public_path = dir.join("backups.pub");
    assert_eq!(mode_of(&secret_path), 0o600);
    assert_eq!(mode_of(&public_path), 0o644);
    let secret = load_secret(&secret_path).unwrap();
    let public = load_recipient(&public_path).unwrap();
    assert_eq!(secret.public().unwrap().key_id_hex(), public.key_id_hex());
    assert_eq!(public.suite(), azlin_drop::SUITE_HYBRID_1024);
    assert!(text.contains(&public.key_id_hex()));
    let secret_text = azlin_drop::secretfile::to_json(&secret).unwrap();
    let value: serde_json::Value = serde_json::from_str(&secret_text).unwrap();
    let b64 = value["secret"].as_str().unwrap();
    assert!(
        !fs::read_to_string(&public_path).unwrap().contains(&b64[..40]),
        "the public file holds nothing of the secret"
    );
}

#[test]
fn keygen_does_not_replace_a_key_without_force() {
    let mut w = World::bare("login-keygen-force");
    let dir = w.path("keys");
    let dir_arg = dir.display().to_string();
    assert_eq!(w.run(&["keygen", "k", "--dir", &dir_arg], b"").code, 0);
    let before = fs::read(dir.join("k.key")).unwrap();
    let again = w.run(&["keygen", "k", "--dir", &dir_arg], b"");
    assert_eq!(again.code, 73, "{}", again.stderr);
    assert_eq!(fs::read(dir.join("k.key")).unwrap(), before, "the secret key is the same file");
    let forced = w.run(&["keygen", "k", "--dir", &dir_arg, "--force"], b"");
    assert_eq!(forced.code, 0, "{}", forced.stderr);
    assert_ne!(fs::read(dir.join("k.key")).unwrap(), before);
}

#[test]
fn keygen_refuses_names_that_are_not_names() {
    let mut w = World::bare("login-keygen-names");
    let long = "n".repeat(65);
    for name in ["", ".hidden", "a/b", "a b", "../x", long.as_str()] {
        let out = w.run(&["keygen", name, "--dir", &w.path("k").display().to_string()], b"");
        assert_eq!(out.code, 64, "{name:?}: {}", out.stderr);
    }
    assert_eq!(w.run(&["keygen"], b"").code, 64);
    assert!(!w.path("k").exists(), "nothing was written");
}

#[test]
fn keygen_says_json() {
    let mut w = World::bare("login-keygen-json");
    let dir = w.path("keys").display().to_string();
    let out = w.run(&["keygen", "k", "--dir", &dir, "--json"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    let v = out.json();
    assert_eq!(v["ok"], true);
    assert_eq!(v["suite"], 5);
    assert_eq!(v["key_id"].as_str().unwrap().len(), 32);
    assert!(v["secret_file"].as_str().unwrap().ends_with("k.key"));
    assert!(!out.out().contains("\"secret\""), "no secret in the answer");
}

#[test]
fn a_secret_key_that_others_can_read_is_refused() {
    let mut w = World::bare("login-secret-open");
    let (secret, _) = w.keygen("k");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&secret, fs::Permissions::from_mode(0o644)).unwrap();
        let failure = load_secret(&secret).unwrap_err();
        assert_eq!(failure.exit, 78);
        assert_eq!(failure.code, "file-too-open");
        assert!(failure.message.contains("chmod 600"));
    }
    #[cfg(not(unix))]
    let _ = secret;
}

fn link_with_inline_credentials(w: &World, name: &str) -> std::path::PathBuf {
    let path = w.path(name);
    let text = r#"{"version":1,"drive":"team","endpoint":"https://s3.example.test","bucket":"b","credentials":{"access_key_id":"AKIATEST","secret_access_key":"not-a-real-secret"}}"#;
    crate::tools::perm::write_file(&path, text.as_bytes(), 0o600, true).unwrap();
    path
}

#[test]
fn login_stores_the_link_and_the_public_key_and_logout_removes_them() {
    let mut w = World::bare("login-store");
    let (_, public) = w.keygen("backups");
    let link = link_with_inline_credentials(&w, "from.json");
    let dir = w.path("home/.config/azdrive");

    w.parts.vars.remove("AZDRIVE_RECIPIENT");
    let out = w.run(
        &["login", "--from-link", &link.display().to_string(), "--recipient", &public.display().to_string()],
        b"",
    );
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.contains("the storage answered"), "{}", out.stderr);
    assert_eq!(mode_of(&dir.join("link.json")), 0o600);
    assert!(dir.join("recipient.pub").is_file());
    let stored = fs::read_to_string(dir.join("link.json")).unwrap();
    assert!(stored.contains("written_by"));

    // The stored login is the one the other commands find, with no flag and no variable.
    let who = w.run(&["whoami"], b"");
    assert_eq!(who.code, 0, "{}", who.stderr);
    let text = who.out();
    assert!(text.contains("https://s3.example.test"), "{text}");
    assert!(text.contains("team"), "{text}");
    assert!(text.contains("seals to     key"), "{text}");
    assert!(text.contains("no end is set"), "{text}");
    assert!(!text.contains("not-a-real-secret"), "whoami never shows a secret");
    assert!(!text.contains("AKIATEST"), "not even the key id of the credential");

    let put = w.run(&["put", "-", "x/a"], b"data");
    assert_eq!(put.code, 0, "put seals to the public key of the login: {}", put.stderr);

    let gone = w.run(&["logout"], b"");
    assert_eq!(gone.code, 0, "{}", gone.stderr);
    assert!(!dir.join("link.json").exists() && !dir.join("recipient.pub").exists());
    assert_eq!(w.run(&["whoami"], b"").code, 78);
    let again = w.run(&["logout"], b"");
    assert_eq!(again.code, 0, "logout twice is fine: {}", again.stderr);
    assert!(again.stderr.contains("no login is stored"), "{}", again.stderr);
}

#[test]
fn the_credentials_stay_in_their_own_file_with_credentials() {
    let mut w = World::bare("login-credentials-file");
    let creds = w.path("creds.json");
    crate::tools::perm::write_file(
        &creds,
        br#"{"access_key_id":"AKIATEST","secret_access_key":"not-a-real-secret"}"#,
        0o600,
        true,
    )
    .unwrap();
    #[cfg(unix)]
    {
        // A link that holds credentials is read only from a private file.
        let open = w.write(
            "open.json",
            br#"{"version":1,"endpoint":"https://s3.example.test","bucket":"b","credentials":{"access_key_id":"X","secret_access_key":"Y"}}"#,
        );
        let refused = w.run(&["login", "--from-link", &open.display().to_string()], b"");
        assert_eq!(refused.code, 78, "{}", refused.stderr);
        assert!(!w.path("home/.config/azdrive/link.json").exists());
    }
    let private = link_with_inline_credentials(&w, "private.json");
    let out = w.run(
        &[
            "login",
            "--from-link",
            &private.display().to_string(),
            "--credentials",
            &creds.display().to_string(),
            "--json",
        ],
        b"",
    );
    assert_eq!(out.code, 0, "{}", out.stderr);
    let stored = fs::read_to_string(w.path("home/.config/azdrive/link.json")).unwrap();
    let value: serde_json::Value = serde_json::from_str(&stored).unwrap();
    let absolute = fs::canonicalize(&creds).unwrap().display().to_string();
    assert_eq!(value["credentials_file"], absolute.as_str());
    assert!(value.get("credentials").is_none(), "the credential is not copied into the link");
    assert!(!stored.contains("not-a-real-secret"));
}

#[test]
fn login_checks_the_storage_unless_told_not_to() {
    let mut w = World::bare("login-check");
    let link = link_with_inline_credentials(&w, "from.json");
    let arg = link.display().to_string();
    w.parts.opener = Box::new(FailingOpener("link-bad:config"));
    let failed = w.run(&["login", "--from-link", &arg], b"");
    assert_eq!(failed.code, 78, "{}", failed.stderr);
    assert!(!w.path("home/.config/azdrive/link.json").exists(), "a login that does not work is not stored");

    let skipped = w.run(&["login", "--from-link", &arg, "--no-check"], b"");
    assert_eq!(skipped.code, 0, "{}", skipped.stderr);
    assert!(skipped.stderr.contains("not asked"), "{}", skipped.stderr);
    assert!(w.path("home/.config/azdrive/link.json").is_file());
}

#[test]
fn login_refuses_what_is_not_a_link_and_what_has_ended() {
    let mut w = World::bare("login-bad");
    let not_json = w.write("not.json", b"hello");
    assert_eq!(w.run(&["login", "--from-link", &not_json.display().to_string()], b"").code, 78);
    let http = w.write(
        "http.json",
        br#"{"version":1,"endpoint":"http://s3.example.test","bucket":"b","credentials_file":"/nowhere"}"#,
    );
    let out = w.run(&["login", "--from-link", &http.display().to_string()], b"");
    assert_eq!(out.code, 78);
    assert!(out.stderr.contains("not https"), "{}", out.stderr);
    assert_eq!(w.run(&["login"], b"").code, 64);
    assert_eq!(w.run(&["login", "--from-link", &w.path("missing").display().to_string()], b"").code, 2);

    let ended = {
        let path = w.path("ended.json");
        let text = format!(
            "{{\"version\":1,\"endpoint\":\"https://s3.example.test\",\"bucket\":\"b\",\"credentials\":{{\"access_key_id\":\"A\",\"secret_access_key\":\"S\",\"expire\":{}}}}}",
            NOW - 1
        );
        crate::tools::perm::write_file(&path, text.as_bytes(), 0o600, true).unwrap();
        path
    };
    let out = w.run(&["login", "--from-link", &ended.display().to_string()], b"");
    assert_eq!(out.code, 77, "{}", out.stderr);
}

#[test]
fn a_prefix_goes_into_a_config_file_this_command_marks() {
    let mut w = World::bare("login-prefix");
    let link = link_with_inline_credentials(&w, "from.json");
    let out = w.run(&["login", "--from-link", &link.display().to_string(), "--prefix", "team-1"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    let config = w.path("home/.config/azdrive/config");
    let text = fs::read_to_string(&config).unwrap();
    assert!(text.starts_with("# written by azdrive login\n"), "{text}");
    assert!(text.contains("AZDRIVE_PREFIX=team-1/") || text.contains("AZDRIVE_PREFIX=team-1"), "{text}");

    let who = w.run(&["whoami", "--json"], b"");
    assert_eq!(who.json()["prefix"], "team-1/", "the next run reads the prefix from the config file");
    assert_eq!(w.run(&["logout"], b"").code, 0);
    assert!(!config.exists());
}

#[test]
fn logout_removes_only_what_login_wrote() {
    let mut w = World::bare("login-logout-ours");
    let dir = w.path("home/.config/azdrive");
    fs::create_dir_all(&dir).unwrap();
    let link = br#"{"version":1,"endpoint":"https://s3.example.test","bucket":"b","credentials_file":"/x"}"#;
    crate::tools::perm::write_file(&dir.join("link.json"), link, 0o600, true).unwrap();
    crate::tools::perm::write_file(&dir.join("config"), b"AZDRIVE_PREFIX=mine/\n", 0o600, true).unwrap();
    let out = w.run(&["logout"], b"");
    assert_eq!(out.code, 2, "{}", out.stderr);
    assert!(out.stderr.contains("not written by azdrive login"), "{}", out.stderr);
    assert!(dir.join("link.json").is_file() && dir.join("config").is_file(), "hand-made files stay");
}

#[test]
fn a_config_file_that_login_did_not_write_is_not_replaced() {
    let mut w = World::bare("login-config-kept");
    let dir = w.path("home/.config/azdrive");
    fs::create_dir_all(&dir).unwrap();
    crate::tools::perm::write_file(&dir.join("config"), b"AZDRIVE_JSON=1\n", 0o600, true).unwrap();
    let link = link_with_inline_credentials(&w, "from.json");
    let out = w.run(&["login", "--from-link", &link.display().to_string(), "--prefix", "p"], b"");
    assert_eq!(out.code, 73, "{}", out.stderr);
    assert_eq!(fs::read_to_string(dir.join("config")).unwrap(), "AZDRIVE_JSON=1\n");
    assert!(!dir.join("link.json").exists(), "nothing was written when one file could not be");
}

#[test]
fn whoami_says_when_the_credential_ends_and_whether_the_keys_belong_together() {
    let mut w = World::new("login-whoami");
    w.keygen("backups");
    let out = w.run(&["whoami"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    let text = out.out();
    assert!(text.contains("in 30 days"), "{text}");
    assert!(text.contains("opens with   key"), "{text}");
    assert!(!text.contains("warning"), "{text}");

    let json = w.run(&["whoami", "--json"], b"");
    let v = json.json();
    assert_eq!(v["keys_match"], true);
    assert_eq!(v["expires"], NOW + 30 * 86_400);
    assert_eq!(v["bucket"], "bucket");
    assert_eq!(v["recipient_key_id"], v["secret_key_id"]);

    let dir = w.path("other");
    assert_eq!(w.run(&["keygen", "o", "--dir", &dir.display().to_string()], b"").code, 0);
    w.set("AZDRIVE_SECRET_FILE", &dir.join("o.key").display().to_string());
    let mismatch = w.run(&["whoami"], b"");
    assert!(mismatch.out().contains("warning"), "{}", mismatch.out());
}
