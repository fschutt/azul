//! The Setup page's library side without a network: what an address, a secret's name and
//! Turso's answers read as, and what counts as encrypted.

use super::*;

fn platform() -> azlin_token::upkeep::TursoPlatform {
    azlin_token::upkeep::TursoPlatform {
        api_token: "t".to_string(),
        org: "acme".to_string(),
        database: "azlin-trial".to_string(),
        base: None,
    }
}

#[test]
fn a_control_database_is_a_libsql_or_https_address() {
    assert!(control_url_ok("libsql://azlin-trial-acme.turso.io"));
    assert!(control_url_ok("https://db.example.com"));
    assert!(control_url_ok(" http://127.0.0.1:8080 "));
    assert!(!control_url_ok("azlin-trial"));
    assert!(!control_url_ok("libsql://"));
    assert!(!control_url_ok("libsql://a b"));
}

#[test]
fn a_secrets_name_is_a_file_and_a_key() {
    assert!(secret_key_ok("cloudflare.token"));
    assert!(secret_key_ok("token-server.turso_api_token"));
    assert!(!secret_key_ok("token"));
    assert!(!secret_key_ok("../x.token"));
    assert!(!secret_key_ok("a.b c"));
    for known in KNOWN_SECRETS {
        assert!(secret_key_ok(known), "{known}");
    }
}

#[test]
fn turso_is_asked_at_its_platform_api_for_the_organisations_database() {
    let p = platform();
    assert_eq!(create_url(&p), "https://api.turso.tech/v1/organizations/acme/databases");
    assert_eq!(
        ctl_token_url(&p),
        "https://api.turso.tech/v1/organizations/acme/databases/azlin-trial/auth/tokens?authorization=full-access"
    );
    let local = azlin_token::upkeep::TursoPlatform {
        base: Some("http://127.0.0.1:9999/".to_string()),
        ..platform()
    };
    assert_eq!(create_url(&local), "http://127.0.0.1:9999/v1/organizations/acme/databases");
}

#[test]
fn a_made_database_is_found_by_its_host_name() {
    let v = serde_json::json!({"database": {"DbId": "x", "Hostname": "azlin-trial-acme.turso.io", "Name": "azlin-trial"}});
    assert_eq!(created_host(&v).as_deref(), Some("azlin-trial-acme.turso.io"));
    assert_eq!(created_host(&serde_json::json!({})), None);
}

#[test]
fn what_is_encrypted_follows_the_stores_and_the_keys() {
    let mut s = SecretsState {
        repo: Some("/x".to_string()),
        identity: true,
        recipients: 1,
        ..SecretsState::default()
    };
    let c = ControlState { token: true, ..ControlState::default() };
    let k = KeysState { token_master: true, map_key: None, map_key_db: None };
    let ok = |rows: &[EncryptionRow], id: &str| rows.iter().find(|r| r.id == id).map(|r| r.ok);
    let rows = encryption_rows(&c, &s, &k);
    assert_eq!(ok(&rows, "secrets-store"), Some(true));
    assert_eq!(ok(&rows, "offsite"), Some(false), "no off-site copy set up");
    s.set = ["offsite.url", "offsite.user", "offsite.password"].map(String::from).to_vec();
    assert_eq!(ok(&encryption_rows(&c, &s, &k), "offsite"), Some(true));
    s.recipients = 0;
    let rows = encryption_rows(&c, &s, &k);
    assert_eq!(ok(&rows, "secrets-store"), Some(false), "encrypted to nobody");
    assert_eq!(ok(&rows, "backups"), Some(false));
    assert_eq!(rows.len(), 7);
}

/// What AzCtl's Setup page reads never unlocks a signing key: the token master and the map key
/// are seen through the public halves kept beside them (the gate asks only when something signs).
#[test]
fn the_setup_status_sees_the_signing_keys_without_unlocking_them() {
    use std::sync::Arc;
    let dir = std::env::temp_dir().join(format!("azctl-setup-keys-{}", std::process::id()));
    let at = |p: &str| dir.join(p).display().to_string();
    let store = Arc::new(crate::ctl::keychain::tests::Counting::default());
    let keys = Arc::new(crate::ctl::keychain::Keyring::new(store.clone()));
    keys.set("trial/turso-token", "a token").unwrap();
    keys.set("trial/token-master", crate::ctl::keychain::tests::MASTERS).unwrap();
    keys.set("trial/map-key", "g0:BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=").unwrap();
    keys.lock();
    let mut io = crate::ctx::Io::new(std::io::sink(), std::io::sink()).with_keyring(keys.clone());
    for (k, v) in [
        ("HOME", at("home")),
        ("AZLIN_CONFIG_DIR", at("config")),
        ("AZLIN_DEV_STATE", at("dev")),
        ("AZLIN_TURSO_URL", "http://127.0.0.1:9".to_string()),
    ] {
        io = io.with_var(k, v);
    }
    let d = crate::ctl::api::setup_status(io, Some("trial")).expect("a status");
    assert!(d.keys.token_master, "the token master is in the key store");
    assert_eq!(d.keys.map_key, Some(0), "the map key's generation, from its public half");
    assert!(d.control.token);
    assert_eq!(store.confirms(), 0, "nothing was unlocked");
    assert_eq!(store.signing_reads(), 0, "no signing key was read");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_schema_gap_names_missing_tables_and_the_columns_a_migration_adds() {
    let have = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        pairs.iter().map(|(t, c)| ((*t).to_string(), (*c).to_string())).collect()
    };
    let (tables, columns) = schema_gap(&[]);
    assert!(tables.iter().any(|t| t == "nodes"), "an empty database misses every table");
    assert!(tables.iter().any(|t| t == "cluster_maps"));
    assert!(columns.is_empty(), "a missing table is made whole, no column of it is listed");
    // a nodes table from before the hardware profiles: its column comes with the next apply
    let (tables, columns) = schema_gap(&have(&[("nodes", "id"), ("nodes", "name")]));
    assert!(!tables.iter().any(|t| t == "nodes"));
    assert!(columns.iter().any(|c| c == "nodes.profile"), "{columns:?}");
    assert!(!columns.iter().any(|c| c.starts_with("blocks.")), "blocks is a missing table");
}

#[test]
fn a_github_remote_names_its_repository_and_ci_is_started_there() {
    assert_eq!(github_repo_of("git@github.com:acme/azul-apps.git").as_deref(), Some("acme/azul-apps"));
    assert_eq!(github_repo_of("https://github.com/acme/azul-apps").as_deref(), Some("acme/azul-apps"));
    assert_eq!(github_repo_of("https://github.com/acme/azul-apps.git/").as_deref(), Some("acme/azul-apps"));
    assert_eq!(github_repo_of("ssh://git@github.com/acme/azul-apps.git").as_deref(), Some("acme/azul-apps"));
    assert_eq!(github_repo_of("git@gitlab.example.com:acme/azul-apps.git"), None);
    assert!(repo_name_ok("acme/azul-apps"));
    assert!(!repo_name_ok("acme"));
    assert!(!repo_name_ok("acme/azul apps"));
    assert_eq!(
        dispatch_url("acme/azul-apps", "iso-image.yml"),
        "https://api.github.com/repos/acme/azul-apps/actions/workflows/iso-image.yml/dispatches"
    );
}

#[test]
fn what_is_encrypted_counts_the_sealed_tokens_and_the_stores_files() {
    let facts = SealFacts {
        store_files: (3, 3),
        recipients: 1,
        identity: true,
        control_token: true,
        token_master: true,
        offsite: true,
        node_tokens: Some((2, 3)),
        block_keys: Some((3, 3)),
        block_secrets: Some((1, 1)),
    };
    let rows = encryption_checks(&facts);
    let state = |id: &str| rows.iter().find(|r| r.id == id).map(|r| r.state);
    assert_eq!(state("secrets-store"), Some(Seal::Encrypted));
    assert_eq!(state("node-tokens"), Some(Seal::Open), "one server's token is not sealed yet");
    assert_eq!(state("block-keys"), Some(Seal::Encrypted));
    assert_eq!(state("client"), Some(Seal::ByDesign));
    let plain = SealFacts { store_files: (2, 3), ..facts.clone() };
    assert_eq!(encryption_checks(&plain).iter().find(|r| r.id == "secrets-store").map(|r| r.state), Some(Seal::Open));
    let unknown = SealFacts { node_tokens: None, ..facts.clone() };
    assert_eq!(encryption_checks(&unknown).iter().find(|r| r.id == "node-tokens").map(|r| r.state), Some(Seal::Unknown));
    let none = SealFacts { node_tokens: Some((0, 0)), ..facts };
    assert_eq!(encryption_checks(&none).iter().find(|r| r.id == "node-tokens").map(|r| r.state), Some(Seal::NoneYet));
}

#[test]
fn a_setting_is_checked_before_it_is_kept() {
    let mut cfg = CtlConfig::default();
    let e = config_change(&mut cfg, "envs.trial.backup_at", "25:99").expect_err("no time of day");
    assert!(e.to_string().contains("HH:MM"), "{e}");
    let a = config_change(&mut cfg, "ci.repo", "acme/azul-apps").expect("a repository");
    assert_eq!(cfg.ci.repo.as_deref(), Some("acme/azul-apps"));
    assert!(a.done);
    assert!(config_change(&mut cfg, "ci.repo", "not a repository").is_err());
}

/// Planning a connection reads the keys' public halves from a test's key store (never this
/// computer's keychain), names the address it replaces and writes nothing.
#[test]
fn connecting_is_planned_first_and_says_which_address_it_replaces() {
    use std::sync::Arc;
    let dir = std::env::temp_dir().join(format!("azctl-setup-connect-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("config")).unwrap();
    let config = dir.join("config").join("ctl.toml");
    std::fs::write(&config, "[envs.trial]\nturso_url = \"libsql://old-acme.turso.io\"\n").unwrap();
    let store = Arc::new(crate::ctl::keychain::tests::Counting::default());
    let keys = Arc::new(crate::ctl::keychain::Keyring::new(store.clone()));
    let io = || {
        let mut io = crate::ctx::Io::new(std::io::sink(), std::io::sink()).with_keyring(keys.clone());
        for (k, v) in [
            ("HOME", dir.join("home")),
            ("AZLIN_CONFIG_DIR", dir.join("config")),
            ("AZLIN_DEV_STATE", dir.join("dev")),
        ] {
            io = io.with_var(k, v);
        }
        io
    };
    let a = crate::ctl::api::setup_connect(io(), Some("trial"), "libsql://new-acme.turso.io", true).expect("a plan");
    assert!(a.dry_run && !a.done);
    assert!(a.steps.iter().any(|s| s.contains("old-acme")), "{:?}", a.steps);
    let after = std::fs::read_to_string(&config).unwrap();
    assert!(after.contains("old-acme") && !after.contains("new-acme"), "a plan changes nothing: {after}");
    assert!(crate::ctl::api::setup_connect(io(), Some("trial"), "new-acme", true).is_err(), "no address");
    assert_eq!(store.confirms(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn several_secrets_are_checked_before_any_is_stored() {
    let cfg = CtlConfig::default();
    let e = secrets_set(&cfg, "trial", r#"{"token-server.turso_org": "acme", "bad name": "x"}"#).expect_err("a bad name");
    assert!(e.to_string().contains("bad name"), "{e}");
    let e = secrets_set(&cfg, "trial", r#"{"token-server.turso_org": " "}"#).expect_err("an empty value");
    assert!(e.to_string().contains("empty"), "{e}");
    assert!(secrets_set(&cfg, "trial", "not json").is_err());
    assert!(secrets_set(&cfg, "trial", "{}").is_err(), "nothing to store");
}

#[test]
fn the_dev_keys_passphrases_are_two_and_different() {
    assert!(dev_passes(r#"{"key": "k", "share": "s"}"#).is_ok());
    assert!(dev_passes(r#"{"key": "k"}"#).is_err(), "share B's is missing");
    assert!(dev_passes(r#"{"key": "same", "share": "same"}"#).is_err(), "share B has its own");
    assert!(dev_passes("k s").is_err());
    let plan = release_key_new("/media/usb/b.sealed", "/tmp/c.txt", None, false).expect_err("a run needs them");
    assert!(plan.to_string().contains("passphrases"), "{plan}");
}

#[test]
fn no_approver_list_is_no_list() {
    assert_eq!(approver_list(&[], &[]), None);
    let broken = azlin_proto::approval::ListRow { seq: 1, doc: "not a list".to_string(), sigs: String::new() };
    let l = approver_list(&[broken], &[]).expect("a list is there");
    assert_eq!(l.seq, 1);
    assert!(!l.valid && l.problem.is_some() && l.approvers.is_empty());
}

/// CI's repository comes from the source folder's own git configuration, read as a file: no git
/// program is needed to show where the images are built.
#[test]
fn the_origin_remote_is_read_from_the_git_configuration_itself() {
    let config = "[core]\n\tbare = false\n[remote \"upstream\"]\n\turl = git@github.com:other/x.git\n\
                  [remote \"origin\"]\n\turl = git@github.com:acme/azul-apps.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n";
    assert_eq!(remote_url(config, "origin").as_deref(), Some("git@github.com:acme/azul-apps.git"));
    assert_eq!(remote_url(config, "upstream").as_deref(), Some("git@github.com:other/x.git"));
    assert_eq!(remote_url("[core]\n", "origin"), None);
    // a worktree's .git is a file naming its git folder, whose commondir holds the config
    let dir = std::env::temp_dir().join(format!("azctl-setup-origin-{}", std::process::id()));
    let main = dir.join("main");
    let wt = dir.join("wt");
    std::fs::create_dir_all(main.join(".git").join("worktrees").join("wt")).unwrap();
    std::fs::create_dir_all(wt.join("iso")).unwrap();
    std::fs::write(main.join(".git").join("config"), config).unwrap();
    std::fs::write(main.join(".git").join("worktrees").join("wt").join("commondir"), "../..\n").unwrap();
    std::fs::write(wt.join(".git"), format!("gitdir: {}\n", main.join(".git").join("worktrees").join("wt").display())).unwrap();
    assert_eq!(origin_url(&wt.join("iso")).as_deref(), Some("git@github.com:acme/azul-apps.git"));
    std::fs::create_dir_all(main.join("iso")).unwrap();
    assert_eq!(origin_url(&main.join("iso")).as_deref(), Some("git@github.com:acme/azul-apps.git"));
    let _ = std::fs::remove_dir_all(&dir);
}
