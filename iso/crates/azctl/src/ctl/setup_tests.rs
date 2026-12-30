//! The Setup page's library side without a network: what an address, a secret's name and
//! Turso's answers read as, and what counts as encrypted.

use super::*;

fn platform() -> azlin_token::upkeep::TursoPlatform {
    azlin_token::upkeep::TursoPlatform {
        api_token: "t".into(),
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
    assert_eq!(
        create_url(&p),
        "https://api.turso.tech/v1/organizations/acme/databases"
    );
    assert_eq!(
        ctl_token_url(&p),
        "https://api.turso.tech/v1/organizations/acme/databases/azlin-trial/auth/tokens?authorization=full-access"
    );
    let local = azlin_token::upkeep::TursoPlatform {
        base: Some("http://127.0.0.1:9999/".to_string()),
        ..platform()
    };
    assert_eq!(
        create_url(&local),
        "http://127.0.0.1:9999/v1/organizations/acme/databases"
    );
}

#[test]
fn a_made_database_is_found_by_its_host_name() {
    let v = serde_json::json!({"database": {"DbId": "x", "Hostname": "azlin-trial-acme.turso.io", "Name": "azlin-trial"}});
    assert_eq!(
        created_host(&v).as_deref(),
        Some("azlin-trial-acme.turso.io")
    );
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
    let c = ControlState {
        token: true,
        ..ControlState::default()
    };
    let k = KeysState {
        token_master: true,
        problem: None,
        map_key: None,
        map_key_db: None,
        map_key_same: None,
    };
    let ok = |rows: &[EncryptionRow], id: &str| rows.iter().find(|r| r.id == id).map(|r| r.ok);
    let rows = encryption_rows(&c, &s, &k);
    assert_eq!(ok(&rows, "secrets-store"), Some(true));
    assert_eq!(ok(&rows, "offsite"), Some(false), "no off-site copy set up");
    s.set = ["offsite.url", "offsite.user", "offsite.password"]
        .map(String::from)
        .to_vec();
    assert_eq!(ok(&encryption_rows(&c, &s, &k), "offsite"), Some(true));
    s.recipients = 0;
    let rows = encryption_rows(&c, &s, &k);
    assert_eq!(
        ok(&rows, "secrets-store"),
        Some(false),
        "encrypted to nobody"
    );
    assert_eq!(ok(&rows, "backups"), Some(false));
    assert_eq!(rows.len(), 7);
}

/// What AzCtl's Setup page reads never unlocks a signing key: the token master and the map key
/// are seen through the public halves kept beside them (the gate asks only when something signs).
#[test]
fn the_setup_status_sees_the_signing_keys_without_unlocking_them() {
    use azlin_proto::placement::fixture;
    use std::sync::Arc;
    let dir = std::env::temp_dir().join(format!("azctl-setup-keys-{}", std::process::id()));
    let at = |p: &str| dir.join(p).display().to_string();
    let store = Arc::new(crate::ctl::keychain::tests::Counting::default());
    let keys = Arc::new(crate::ctl::keychain::Keyring::new(store.clone()));
    keys.set("trial/turso-token", "a token").unwrap();
    keys.set("trial/token-master", crate::ctl::keychain::tests::MASTERS)
        .unwrap();
    keys.set("trial/map-key", &fixture::map_key(0).entry())
        .unwrap();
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
    assert_eq!(
        d.keys.map_key,
        Some(0),
        "the map key's generation, from its public half"
    );
    assert!(d.control.token);
    assert_eq!(store.confirms(), 0, "nothing was unlocked");
    assert_eq!(store.signing_reads(), 0, "no signing key was read");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_schema_gap_names_missing_tables_and_the_columns_a_migration_adds() {
    let have = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(t, c)| ((*t).to_string(), (*c).to_string()))
            .collect()
    };
    let (tables, columns) = schema_gap(&[]);
    assert!(
        tables.iter().any(|t| t == "nodes"),
        "an empty database misses every table"
    );
    assert!(tables.iter().any(|t| t == "cluster_maps"));
    assert!(
        columns.is_empty(),
        "a missing table is made whole, no column of it is listed"
    );
    // a nodes table from before the hardware profiles: its column comes with the next apply
    let (tables, columns) = schema_gap(&have(&[("nodes", "id"), ("nodes", "name")]));
    assert!(!tables.iter().any(|t| t == "nodes"));
    assert!(columns.iter().any(|c| c == "nodes.profile"), "{columns:?}");
    assert!(
        !columns.iter().any(|c| c.starts_with("blocks.")),
        "blocks is a missing table"
    );
}

#[test]
fn a_ci_repository_is_owner_and_name() {
    assert!(super::super::github::repo_name_ok("acme/azul-apps"));
    assert!(!super::super::github::repo_name_ok("acme"));
    assert!(!super::super::github::repo_name_ok("acme/azul apps"));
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
        local: false,
        unread: Vec::new(),
    };
    let rows = encryption_checks(&facts);
    let state = |id: &str| rows.iter().find(|r| r.id == id).map(|r| r.state);
    assert_eq!(state("secrets-store"), Some(Seal::Encrypted));
    assert_eq!(
        state("node-tokens"),
        Some(Seal::Open),
        "one server's token is not sealed yet"
    );
    assert_eq!(state("block-keys"), Some(Seal::Encrypted));
    assert_eq!(state("client"), Some(Seal::ByDesign));
    let plain = SealFacts {
        store_files: (2, 3),
        ..facts.clone()
    };
    assert_eq!(
        encryption_checks(&plain)
            .iter()
            .find(|r| r.id == "secrets-store")
            .map(|r| r.state),
        Some(Seal::Open)
    );
    let unknown = SealFacts {
        node_tokens: None,
        ..facts.clone()
    };
    assert_eq!(
        encryption_checks(&unknown)
            .iter()
            .find(|r| r.id == "node-tokens")
            .map(|r| r.state),
        Some(Seal::Unknown)
    );
    let none = SealFacts {
        node_tokens: Some((0, 0)),
        ..facts
    };
    assert_eq!(
        encryption_checks(&none)
            .iter()
            .find(|r| r.id == "node-tokens")
            .map(|r| r.state),
        Some(Seal::NoneYet)
    );
}

/// The local environment's own database takes tokens made from the stack's seed and gives its
/// servers no Turso tokens: nothing to seal there. The secrets store still counts its files.
#[test]
fn the_local_environments_database_tokens_are_sealed_by_design() {
    let local = SealFacts {
        store_files: (3, 3),
        recipients: 1,
        identity: true,
        control_token: false,
        token_master: true,
        offsite: true,
        node_tokens: Some((0, 2)),
        block_keys: Some((2, 2)),
        block_secrets: Some((1, 1)),
        local: true,
        unread: Vec::new(),
    };
    let state = |f: &SealFacts, id: &str| {
        encryption_checks(f)
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.state)
    };
    assert_eq!(state(&local, "control-token"), Some(Seal::ByDesign));
    assert_eq!(state(&local, "node-tokens"), Some(Seal::ByDesign));
    assert_eq!(state(&local, "secrets-store"), Some(Seal::Encrypted));
    let unsealed = SealFacts {
        store_files: (1, 3),
        ..local.clone()
    };
    assert_eq!(
        state(&unsealed, "secrets-store"),
        Some(Seal::Open),
        "the files still count"
    );
    let empty = SealFacts {
        store_files: (0, 0),
        ..local.clone()
    };
    assert_eq!(state(&empty, "secrets-store"), Some(Seal::Open), "no files");
    let elsewhere = SealFacts {
        local: false,
        ..local
    };
    assert_eq!(state(&elsewhere, "control-token"), Some(Seal::Open));
    assert_eq!(state(&elsewhere, "node-tokens"), Some(Seal::Open));
}

/// The secrets store's files are sealed files, or age files written armored from before
/// (`secrets::encrypt`): each form counts as encrypted, plain YAML does not.
#[test]
fn a_sealed_file_and_an_armored_age_file_count_as_encrypted() {
    use super::super::sealed_to::{Accepted, Knows, LIST};
    use super::super::secrets::Identity;
    use age::secrecy::ExposeSecret;
    let sealed_for = |id: Identity| {
        let repo = tempfile::tempdir().unwrap();
        std::fs::write(repo.path().join(LIST), id.public()).unwrap();
        let list = Accepted::of(repo.path(), &Knows::Own(id)).unwrap();
        list.seal(b"token: \"x\"\n").unwrap()
    };
    assert!(file_sealed(&sealed_for(Identity::generate())));
    let older = age::x25519::Identity::generate().to_string();
    let sealed = sealed_for(Identity::parse(older.expose_secret()).unwrap());
    assert!(file_sealed(&sealed), "{}", String::from_utf8_lossy(&sealed));
    assert!(file_sealed(b"age-encryption.org/v1\n-> X25519 abc\n"));
    assert!(!file_sealed(b"token: \"x\"\n"));
    assert!(!file_sealed(b""));
}

/// Making the database at Turso keeps the Workers' access to it in the secrets store too, when
/// there is one.
#[test]
fn making_the_database_at_turso_keeps_the_workers_access_in_the_secrets_store() {
    let workers = |steps: Vec<String>| steps.iter().any(|s| s.contains("for the token server"));
    assert!(workers(turso_steps(&platform(), "default", "trial", true)));
    assert!(!workers(turso_steps(
        &platform(),
        "default",
        "trial",
        false
    )));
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
    std::fs::write(
        &config,
        "[envs.trial]\nturso_url = \"libsql://old-acme.turso.io\"\n",
    )
    .unwrap();
    let store = Arc::new(crate::ctl::keychain::tests::Counting::default());
    let keys = Arc::new(crate::ctl::keychain::Keyring::new(store.clone()));
    let io = || {
        let mut io =
            crate::ctx::Io::new(std::io::sink(), std::io::sink()).with_keyring(keys.clone());
        for (k, v) in [
            ("HOME", dir.join("home")),
            ("AZLIN_CONFIG_DIR", dir.join("config")),
            ("AZLIN_DEV_STATE", dir.join("dev")),
        ] {
            io = io.with_var(k, v);
        }
        io
    };
    let a = crate::ctl::api::setup_connect(io(), Some("trial"), "libsql://new-acme.turso.io", true)
        .expect("a plan");
    assert!(a.dry_run && !a.done);
    assert!(
        a.steps.iter().any(|s| s.contains("old-acme")),
        "{:?}",
        a.steps
    );
    let after = std::fs::read_to_string(&config).unwrap();
    assert!(
        after.contains("old-acme") && !after.contains("new-acme"),
        "a plan changes nothing: {after}"
    );
    assert!(
        crate::ctl::api::setup_connect(io(), Some("trial"), "new-acme", true).is_err(),
        "no address"
    );
    assert_eq!(store.confirms(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn several_secrets_are_checked_before_any_is_stored() {
    let cfg = CtlConfig::default();
    let e = secrets_set(
        &cfg,
        "trial",
        r#"{"token-server.turso_org": "acme", "bad name": "x"}"#,
    )
    .expect_err("a bad name");
    assert!(e.to_string().contains("bad name"), "{e}");
    let e = secrets_set(&cfg, "trial", r#"{"token-server.turso_org": " "}"#)
        .expect_err("an empty value");
    assert!(e.to_string().contains("empty"), "{e}");
    assert!(secrets_set(&cfg, "trial", "not json").is_err());
    assert!(
        secrets_set(&cfg, "trial", "{}").is_err(),
        "nothing to store"
    );
}

#[test]
fn the_dev_keys_passphrases_are_two_and_different() {
    assert!(dev_passes(r#"{"key": "k", "share": "s"}"#).is_ok());
    assert!(
        dev_passes(r#"{"key": "k"}"#).is_err(),
        "share B's is missing"
    );
    assert!(
        dev_passes(r#"{"key": "same", "share": "same"}"#).is_err(),
        "share B has its own"
    );
    assert!(dev_passes("k s").is_err());
    let plan = release_key_new("/media/usb/b.sealed", "/tmp/c.txt", None, false)
        .expect_err("a run needs them");
    assert!(plan.to_string().contains("passphrases"), "{plan}");
}

#[test]
fn no_approver_list_is_no_list() {
    assert_eq!(approver_list(&[], &[]), None);
    let broken = azlin_proto::approval::ListRow {
        seq: 1,
        doc: "not a list".to_string(),
        sigs: String::new(),
    };
    let l = approver_list(&[broken], &[]).expect("a list is there");
    assert_eq!(l.seq, 1);
    assert!(!l.valid && l.problem.is_some() && l.approvers.is_empty());
}

/// CI's repository comes from the source folder's own git configuration (gix, EXTFIX25's
/// ctl/git.rs): no git program is needed to show where the images are built.
#[test]
fn the_ci_repository_is_the_source_folders_github_origin_unless_one_is_set() {
    let dir = std::env::temp_dir().join(format!("azctl-setup-origin-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("iso")).unwrap();
    super::super::git::init(&dir).unwrap();
    let config = dir.join(".git").join("config");
    let mut text = std::fs::read_to_string(&config).unwrap_or_default();
    text.push_str("[remote \"origin\"]\n\turl = git@github.com:acme/azul-apps.git\n");
    std::fs::write(&config, text).unwrap();
    let mut cfg = CtlConfig::default();
    let source = dir.join("iso");
    assert_eq!(
        ci_repo(&cfg, Some(&source)).as_deref(),
        Some("acme/azul-apps")
    );
    cfg.ci.repo = Some("other/fork".to_string());
    assert_eq!(
        ci_repo(&cfg, Some(&source)).as_deref(),
        Some("other/fork"),
        "the setting wins"
    );
    assert_eq!(
        ci_repo(&CtlConfig::default(), None),
        None,
        "no source folder, no setting"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// ARCH27 K11 (setup.rs:372-378, 404-411): a database address with its token (`?authToken=`, or a
/// password before the host) went into ctl.toml, a plain file, and into the plan's text. It is
/// refused before anything is written, without quoting it; the address alone goes in.
#[test]
fn k11_a_database_address_with_its_token_never_reaches_ctl_toml() {
    let jwt = "eyJhbGciOiJFZERTQSJ9.eyJhIjoicnciLCJleHAiOjE3NjB9.c2lnbmF0dXJl";
    for url in [
        format!("libsql://azlin-trial-acme.turso.io?authToken={jwt}"),
        "https://admin:hunter2@db.example.com".to_string(),
    ] {
        let mut cfg = CtlConfig::default();
        let e = connect(&mut cfg, "trial", &url, None, true).expect_err("refused");
        assert_eq!(super::super::out::kind_of(&e), super::super::out::USAGE);
        let shown = format!("{e:#}");
        assert!(
            !shown.contains("c2lnbmF0dXJl") && !shown.contains("hunter2"),
            "{shown}"
        );
        let e = cfg.set("envs.trial.turso_url", &url).expect_err("refused");
        assert!(!format!("{e:#}").contains("hunter2"), "{e:#}");
        assert_eq!(cfg.env_config("trial").turso_url, None, "nothing kept");
    }
    let mut cfg = CtlConfig::default();
    let plain = "libsql://azlin-trial-acme.turso.io?tls=1";
    cfg.set("envs.trial.turso_url", plain).unwrap();
    assert_eq!(cfg.env_config("trial").turso_url.as_deref(), Some(plain));
}

/// REVIEW28 C6-17: a GitHub token in the user part of an address (`https://ghp_..@github.com/..`)
/// has no colon, so it passed for a name and went into ctl.toml. A web address with any user part
/// is refused; an ssh address keeps its user name (`git@host` is how a repository is reached), and
/// so does an address with none.
#[test]
fn c6_17_a_token_in_the_user_part_of_a_web_address_is_refused_and_an_ssh_user_is_not() {
    use super::super::config::url_carries_secret;
    for bad in [
        "https://ghp_0123456789abcdef0123456789abcdef0123@github.com/acme/secrets.git",
        "http://token@git.example.org/acme/secrets.git",
        "HTTPS://ghp_xxx@github.com/acme/secrets.git",
        "https://user:pass@github.com/acme/secrets.git",
        "ssh://git:hunter2@github.com/acme/secrets.git",
    ] {
        assert!(url_carries_secret(bad), "{bad}");
    }
    for ok in [
        "https://github.com/acme/secrets.git",
        "ssh://git@github.com/acme/secrets.git",
        "git@github.com:acme/secrets.git",
        "/home/me/secrets",
        "libsql://azlin-trial-acme.turso.io?tls=1",
    ] {
        assert!(!url_carries_secret(ok), "{ok}");
    }
    let mut cfg = CtlConfig::default();
    let e = cfg
        .set(
            "secrets.repo",
            "https://ghp_0123456789abcdef0123456789abcdef0123@github.com/acme/secrets.git",
        )
        .expect_err("refused");
    assert!(!format!("{e:#}").contains("ghp_"), "{e:#}");
    cfg.set("secrets.repo", "ssh://git@github.com/acme/secrets.git")
        .expect("an ssh user is a name");
}

/// This computer's key is the database's only when the row of its generation holds its open half. The same generation with another key
/// (made on another computer, or a row that was changed) is not; no key here or no such row says nothing.
#[test]
fn a_map_key_of_the_databases_generation_with_another_public_half_is_not_the_same() {
    use azlin_proto::placement::fixture;
    let (first, second) = (fixture::map_key(0), fixture::map_key(1));
    let rows = vec![
        (0, first.public().to_string()),
        (1, second.public().to_string()),
    ];
    assert_eq!(map_key_same(Some(&second.card()), &rows), Some(true));
    assert_eq!(
        map_key_same(Some(&first.card()), &rows),
        Some(true),
        "an older generation"
    );
    let another = fixture::map_key_of(&fixture::root(), 1, 9);
    assert_eq!(map_key_same(Some(&another.card()), &rows), Some(false));
    let changed = vec![(1, "BBB=".to_string())];
    assert_eq!(map_key_same(Some(&second.card()), &changed), Some(false));
    let third = fixture::map_key(2);
    assert_eq!(
        map_key_same(Some(&third.card()), &rows),
        None,
        "no row of it"
    );
    assert_eq!(map_key_same(None, &rows), None);
}

/// ARCH27 C41: setup gave the watcher azctl's own full-access token. It asks Turso for one of the
/// watcher's own tables: no full access, reads where its rules read, writes on its pages, marks
/// and CT rows, nothing of the drives, the payments' books, the operators or the schema.
#[test]
fn c41_the_watcher_gets_a_token_of_its_own_tables() {
    let (url, body) = watcher_token_request(&platform());
    assert_eq!(
        url,
        "https://api.turso.tech/v1/organizations/acme/databases/azlin-trial/auth/tokens"
    );
    assert!(!url.contains("full-access"));
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let rules = v["fine_grained_permissions"].as_array().expect("rules");
    let tables = |i: usize| -> Vec<String> {
        rules[i]["t"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t.as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(rules[0]["a"], serde_json::json!(["data_read"]));
    let (reads, writes) = (tables(0), tables(1));
    assert!(writes.contains(&"pages".to_string()) && reads.contains(&"nodes".to_string()));
    for kept_away in [
        "drives",
        "drive_tokens",
        "checkouts",
        "operator_keys",
        "rollout_log",
        "schema_meta",
        "master_generations",
    ] {
        assert!(
            !reads.iter().chain(&writes).any(|t| t == kept_away),
            "{kept_away}"
        );
    }
    let schema: std::collections::BTreeSet<String> =
        azlin_proto::hrana::schema_columns(super::super::control::SCHEMA_SQL)
            .into_iter()
            .map(|(t, _, _)| t)
            .collect();
    for t in reads.iter().chain(&writes) {
        assert!(schema.contains(t), "{t} is no table of control.sql");
    }
}

/// ARCH28 AR3-2 N-3: the Setup page's "this computer holds the key" was `keychain::get().is_some()`,
/// so a keychain that could not be read showed the key as missing and invited `secrets init`
/// (N-1). A read that failed is the page's own state: the reason, beside the key not shown as held.
#[test]
fn x_ar3_n3_the_setup_page_says_the_key_could_not_be_read_not_that_it_is_missing() {
    use super::super::keychain::tests::{run_with, Counting, LOCKED};
    use super::super::keychain::KeyStore;
    let dir = tempfile::tempdir().unwrap();
    let store = std::sync::Arc::new(Counting::default());
    let status = |store: &std::sync::Arc<Counting>| {
        let io = run_with(store, dir.path()).with_var("AZLIN_TURSO_URL", "http://127.0.0.1:9");
        crate::ctl::api::setup_status(io, Some("trial")).expect("a status")
    };
    // the keychain holds none: missing, and nothing to explain
    let d = status(&store);
    assert!(!d.secrets.identity);
    assert_eq!(d.secrets.problem, None, "missing is not a problem to read");
    // it holds one
    let identity = age::x25519::Identity::generate();
    store
        .set(
            super::super::secrets::IDENTITY_SECRET,
            age::secrecy::ExposeSecret::expose_secret(&identity.to_string()),
        )
        .unwrap();
    let d = status(&store);
    assert!(d.secrets.identity);
    assert_eq!(d.secrets.problem, None);
    // it cannot be read: not held as far as the page knows, and the reason says why
    store.lock_up(true);
    let d = status(&store);
    assert!(!d.secrets.identity);
    let why = d
        .secrets
        .problem
        .expect("N-3: a keychain that could not be read showed the key as missing, with no reason");
    assert!(why.contains(LOCKED), "{why}");
}

/// A link in the place of a file of the secrets repo (somebody who can push put it there) is not
/// opened by the Setup page: it says why, and counts neither the link nor what it points at.
#[cfg(unix)]
#[test]
fn s0843_the_setup_page_opens_no_link_of_the_secrets_repo() {
    use super::super::keychain::tests::{run_with, Counting};
    use super::super::secrets;
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let store = std::sync::Arc::new(Counting::default());
    let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
    let mut cfg = CtlConfig::default();
    secrets::init(&mut cfg, true).expect("secrets init --local");
    secrets::set(&cfg, "trial/cloudflare.token", "t1").unwrap();
    let state = secrets_state(&cfg, "trial");
    assert_eq!(state.set, ["cloudflare.token"]);
    assert_eq!(state.problem, None);
    let (sealed, all) = store_files(&cfg, "trial");
    assert_eq!(sealed, all, "every file of a new repo is sealed");

    let trial = secrets::repo(&cfg, false).unwrap().join("trial");
    let elsewhere = dir.path().join("elsewhere.age");
    std::fs::rename(trial.join("cloudflare.yaml.age"), &elsewhere).unwrap();
    symlink(&elsewhere, trial.join("cloudflare.yaml.age")).unwrap();
    let state = secrets_state(&cfg, "trial");
    assert!(
        state.set.is_empty(),
        "read through the link: {:?}",
        state.set
    );
    let why = state.problem.expect("the page says why");
    assert!(why.contains("cloudflare.yaml.age"), "{why}");
    assert_eq!(store_files(&cfg, "trial"), (sealed - 1, all - 1));
}

/// N-3: the Setup page's connect made the JWT seed and the token master when their public halves
/// were not found, and a keychain that could not be read finds none. The step stops with the
/// reason, before it changed anything, in its plan as in its run.
#[test]
fn x_ar3_n3_connect_makes_no_seed_or_master_when_the_key_store_cannot_say() {
    use super::super::keychain::tests::{run_with, Counting, LOCKED};
    let dir = tempfile::tempdir().unwrap();
    let store = std::sync::Arc::new(Counting::default());
    let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
    let url = "libsql://127.0.0.1:8080?tls=0";
    let mut cfg = CtlConfig::default();
    // the keychain holds none: the step makes both, and the plan said so
    let plan = connect(&mut cfg, "trial", url, None, true).expect("the plan");
    assert!(
        plan.steps.iter().any(|s| s.contains("seed")),
        "{:?}",
        plan.steps
    );
    assert!(
        plan.steps.iter().any(|s| s.contains("master")),
        "{:?}",
        plan.steps
    );
    connect(&mut cfg, "trial", url, Some("a-token"), false).expect("connect");
    let (seed, master) = (
        store
            .held("trial/jwt-seed")
            .expect("the seed is made when there is none"),
        store
            .held("trial/token-master")
            .expect("the master is made when there is none"),
    );
    let writes = store.writes();

    store.lock_up(true);
    let mut cfg = CtlConfig::default();
    for dry_run in [true, false] {
        let r = connect(&mut cfg, "trial", url, Some("a-token"), dry_run);
        let e = r.expect_err(
            "N-3: a key store that could not be read was taken for one without a seed or a master",
        );
        let said = format!("{e:#}");
        assert!(said.contains(LOCKED), "dry_run={dry_run}: {said}");
        assert_eq!(super::super::out::kind_of(&e), out::FAILED, "{said}");
    }
    assert_eq!(
        store.held("trial/jwt-seed").as_deref(),
        Some(seed.as_str()),
        "the seed was written over"
    );
    assert_eq!(
        store.held("trial/token-master").as_deref(),
        Some(master.as_str()),
        "the master was written over"
    );
    assert_eq!(store.writes(), writes, "nothing was written");
    assert!(
        cfg.env_config("trial").turso_url.is_none(),
        "the address was kept although the step stopped"
    );

    // it answers again: both are there and stay
    store.lock_up(false);
    connect(&mut cfg, "trial", url, None, false).expect("connect again");
    assert_eq!(store.held("trial/jwt-seed").as_deref(), Some(seed.as_str()));
    assert_eq!(
        store.held("trial/token-master").as_deref(),
        Some(master.as_str())
    );
    assert_eq!(store.writes(), writes, "found, not made again");
}

/// N-3: the GitHub token and the token master of the Setup page are read the same way: a key store
/// that could not be read has a reason beside them, and they are not shown as missing.
#[test]
fn x_ar3_n3_the_ci_token_and_the_master_say_could_not_read_not_missing() {
    use super::super::keychain::tests::{run_with, Counting, LOCKED};
    use super::super::keychain::KeyStore;
    let dir = tempfile::tempdir().unwrap();
    let store = std::sync::Arc::new(Counting::default());
    let status = |store: &std::sync::Arc<Counting>| {
        let io = run_with(store, dir.path()).with_var("AZLIN_TURSO_URL", "http://127.0.0.1:9");
        crate::ctl::api::setup_status(io, Some("trial")).expect("a status")
    };
    let d = status(&store);
    assert!(!d.ci.token && !d.keys.token_master);
    assert_eq!(
        (d.ci.problem, d.keys.problem),
        (None, None),
        "missing is not unread"
    );
    store
        .set(super::super::github::TOKEN_SECRET, "ghp_token")
        .unwrap();
    store
        .set(
            "trial/token-master.pub",
            "g1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        )
        .unwrap();
    let d = status(&store);
    assert!(d.ci.token && d.keys.token_master, "{d:?}");
    assert_eq!((d.ci.problem, d.keys.problem), (None, None));
    store.lock_up(true);
    let d = status(&store);
    assert!(!d.ci.token && !d.keys.token_master);
    for (what, why) in [
        ("the CI token", d.ci.problem),
        ("the master", d.keys.problem),
    ] {
        let why = why.unwrap_or_else(|| panic!("N-3: {what} showed as missing, with no reason"));
        assert!(why.contains(LOCKED), "{what}: {why}");
    }
}

/// N-3: what the key store could not say is `Unknown` among the encryption checks, not `Open`
/// (not encrypted, with a button that does something about it).
#[test]
fn x_ar3_n3_the_encryption_checks_are_unknown_for_what_the_key_store_could_not_say() {
    let facts = SealFacts {
        store_files: (3, 3),
        recipients: 1,
        identity: false,
        control_token: true,
        token_master: false,
        offsite: true,
        node_tokens: Some((2, 2)),
        block_keys: Some((2, 2)),
        block_secrets: Some((1, 1)),
        local: false,
        unread: Vec::new(),
    };
    let state = |f: &SealFacts, id: &str| {
        encryption_checks(f)
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.state)
    };
    assert_eq!(state(&facts, "secrets-store"), Some(Seal::Open));
    assert_eq!(state(&facts, "token-master"), Some(Seal::Open));
    let unread = SealFacts {
        unread: vec!["secrets-store", "token-master"],
        ..facts
    };
    assert_eq!(state(&unread, "secrets-store"), Some(Seal::Unknown));
    assert_eq!(state(&unread, "token-master"), Some(Seal::Unknown));
    assert_eq!(
        state(&unread, "offsite"),
        Some(Seal::Encrypted),
        "the rest reads as it did"
    );
}

/// N-3, through the call the Encryption page makes: a locked key store makes the secrets-store and
/// token-master checks unknown.
#[tokio::test]
async fn x_ar3_n3_the_encryption_status_is_unknown_when_the_key_store_cannot_be_read() {
    use super::super::keychain::tests::{run_with, Counting};
    let dir = tempfile::tempdir().unwrap();
    let store = std::sync::Arc::new(Counting::default());
    let io = run_with(&store, dir.path()).with_var("AZLIN_TURSO_URL", "http://127.0.0.1:9");
    let (_run, _entered) = crate::ctx::begin(io);
    let cfg = CtlConfig::default();
    let state =
        |doc: &EncryptionDoc, id: &str| doc.checks.iter().find(|c| c.id == id).map(|c| c.state);
    let doc = encryption_status(&cfg, "trial").await;
    assert_eq!(
        state(&doc, "secrets-store"),
        Some(Seal::Open),
        "no identity: not encrypted"
    );
    store.lock_up(true);
    let doc = encryption_status(&cfg, "trial").await;
    assert_eq!(state(&doc, "secrets-store"), Some(Seal::Unknown));
    assert_eq!(state(&doc, "token-master"), Some(Seal::Unknown));
}

// ---- C2-18: a stopped `turso_create` is finished by running it again --------------------------

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;

use super::super::stub_http::{Reply, StubServer};

const HOST: &str = "azlin-trial-acme.turso.io";
const MAKE: &str = "/v1/organizations/acme/databases";
const DESCRIBE: &str = "/v1/organizations/acme/databases/azlin-trial";
const CTL_TOKEN: &str =
    "/v1/organizations/acme/databases/azlin-trial/auth/tokens?authorization=full-access";
const WATCHER_TOKEN: &str = "/v1/organizations/acme/databases/azlin-trial/auth/tokens";

/// Turso's Platform API as far as `turso_create` asks it: it makes the database once and answers
/// 409 to the next making, describes it, and makes azctl's token and the watcher's (each numbered,
/// so a test sees which one was kept); a token request is refused (500) while its refusals are
/// not spent.
#[derive(Default)]
struct PlatformApi {
    made: AtomicBool,
    hides_it: AtomicBool,
    ctl_refusals: AtomicUsize,
    watcher_refusals: AtomicUsize,
    ctl_tokens: AtomicUsize,
    watcher_tokens: AtomicUsize,
}

impl PlatformApi {
    fn serve(self: &Arc<Self>) -> StubServer {
        let api = self.clone();
        StubServer::start(move |r| {
            let refuses =
                |n: &AtomicUsize| n.try_update(SeqCst, SeqCst, |v| v.checked_sub(1)).is_ok();
            let token = |kind: &str, n: &AtomicUsize| {
                Reply::json(
                    200,
                    json!({ "jwt": format!("{kind}-token-{}", n.fetch_add(1, SeqCst) + 1) }),
                )
            };
            match (r.method.as_str(), r.path.as_str()) {
                ("POST", MAKE) if api.made.swap(true, SeqCst) => {
                    Reply::json(409, json!({ "error": "database already exists" }))
                }
                ("POST", MAKE) => Reply::json(
                    200,
                    json!({ "database": { "DbId": "d1", "Hostname": HOST, "Name": "azlin-trial" } }),
                ),
                ("GET", DESCRIBE) if api.hides_it.load(SeqCst) => {
                    Reply::json(404, json!({ "error": "no such database" }))
                }
                ("GET", DESCRIBE) => Reply::json(
                    200,
                    json!({ "database": { "DbId": "d1", "Hostname": HOST, "Name": "azlin-trial" } }),
                ),
                ("POST", CTL_TOKEN) if refuses(&api.ctl_refusals) => {
                    Reply::json(500, json!({ "error": "try again" }))
                }
                ("POST", CTL_TOKEN) => token("ctl", &api.ctl_tokens),
                ("POST", WATCHER_TOKEN) if refuses(&api.watcher_refusals) => {
                    Reply::json(500, json!({ "error": "try again" }))
                }
                ("POST", WATCHER_TOKEN) => token("watcher", &api.watcher_tokens),
                _ => Reply::text(404, "no such route"),
            }
        })
    }
}

/// The store `secrets init --local` made, named as the local stack names its own (the run's
/// variable: nothing is pulled from it, it has no remote) and configured: `turso_create` keeps
/// secrets in a store the configuration names, and says "not set up yet" for any other.
fn a_configured_local_store(cfg: &mut CtlConfig) {
    let store = super::super::secrets::clone_dir(cfg);
    crate::ctx::set_var(super::super::secrets::REPO_ENV, &store);
    cfg.set("secrets.repo", &store.display().to_string())
        .expect("the store's path");
}

/// How often the stand-in was asked `method path`.
fn asked(server: &StubServer, method: &str, path: &str) -> usize {
    server
        .seen()
        .iter()
        .filter(|s| s.method == method && s.path == path)
        .count()
}

/// C2-18: the watcher's token is refused after the database, the connection and the secrets are
/// done. The error lists what was done and says what to run; the re-run uses the database that
/// exists, keeps azctl's token the first run made (a second one never ends either), and finishes
/// the watcher's. The secrets were kept before the watcher's token was asked: the first run's
/// refusal left them, where the seven were written after it and none was.
#[tokio::test]
async fn c2_18_a_turso_create_that_stopped_at_the_watchers_token_is_finished_by_running_it_again() {
    use super::super::keychain::tests::{run_with, Counting};
    use super::super::secrets;
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(Counting::default());
    let (_run, _entered) = crate::ctx::begin(run_with(&keys, dir.path()));
    let mut cfg = CtlConfig::default();
    secrets::init(&mut cfg, true).expect("secrets init");
    a_configured_local_store(&mut cfg);
    let api = Arc::new(PlatformApi::default());
    api.watcher_refusals.store(1, SeqCst);
    let server = api.serve();
    let p = azlin_token::upkeep::TursoPlatform {
        base: Some(server.base.clone()),
        ..platform()
    };
    let url = format!("libsql://{HOST}");

    // the plan asks Turso for the name (X-DELTA-OPS-CMD-22) and makes nothing
    let plan = turso_create(&mut cfg, "trial", &p, "default", true)
        .await
        .expect("a plan");
    assert!(plan.dry_run);
    assert_eq!(
        server
            .seen()
            .iter()
            .map(|s| (s.method.as_str(), s.path.as_str()))
            .collect::<Vec<_>>(),
        [("GET", DESCRIBE)],
        "the plan describes the database and makes nothing"
    );

    let e = turso_create(&mut cfg, "trial", &p, "default", false)
        .await
        .expect_err("the watcher's token was refused");
    let said = format!("{e:#}");
    assert!(said.contains("no token for the watcher"), "{said}");
    assert_eq!(out::kind_of(&e), out::REFUSED, "{said}");
    let half = e
        .downcast_ref::<out::HalfDone>()
        .expect("C2-18: the error says what was done");
    assert_eq!(
        half.completed.len(),
        3,
        "the database, the connection and the secrets: {:?}",
        half.completed
    );
    assert!(
        half.next.as_deref().is_some_and(|n| n.contains("again")),
        "C2-18: the error says what finishes it: {half:?}"
    );
    assert_eq!(
        cfg.env_config("trial").turso_url.as_deref(),
        Some(url.as_str()),
        "connected"
    );
    assert_eq!(
        keys.held("trial/turso-token").as_deref(),
        Some("ctl-token-1")
    );
    for (key, want) in [
        ("token-server.turso_org", "acme"),
        ("token-server.turso_database", "azlin-trial"),
        ("token-server.control_url", url.as_str()),
        ("token-server.control_token", "ctl-token-1"),
        ("watcher.control_url", url.as_str()),
    ] {
        assert_eq!(
            secrets::get(&cfg, &format!("trial/{key}")).unwrap_or_default(),
            want,
            "C2-18: {key} was not kept before the watcher's token was asked"
        );
    }
    // the store's template holds the key, empty: "never made" is the key READ and empty, and a read
    // that fails (a store that does not read, a key that is gone) is not it (X-DELTA-TESTFIX-3)
    assert_eq!(
        secrets::get(&cfg, "trial/watcher.control_token").expect("the template's key"),
        "",
        "the watcher's token was never made"
    );

    // the re-run: the database that exists is used, nothing is made twice that does not need to be
    let done = turso_create(&mut cfg, "trial", &p, "default", false)
        .await
        .expect("C2-18: the re-run was refused with 409");
    assert!(
        done.warnings.iter().any(|w| w.contains("existed already")),
        "{:?}",
        done.warnings
    );
    assert_eq!(done.result["url"], url.as_str());
    assert_eq!(
        secrets::get(&cfg, "trial/watcher.control_token").unwrap(),
        "watcher-token-1"
    );
    assert_eq!(
        keys.held("trial/turso-token").as_deref(),
        Some("ctl-token-1"),
        "azctl's token is the first run's"
    );
    assert_eq!(asked(&server, "POST", MAKE), 2);
    // trial is connected when it is run again, so the run asks Turso before it makes anything (a
    // database made for a connected environment would replace the connection: X-DELTA-OPS-CMD-22),
    // and again for the address after the 409
    assert_eq!(
        asked(&server, "GET", DESCRIBE),
        3,
        "the plan's, the re-run's before it makes anything, and the re-run's after the 409"
    );
    assert_eq!(
        asked(&server, "POST", CTL_TOKEN),
        1,
        "C2-18: the re-run made another token that never ends"
    );
    assert_eq!(asked(&server, "POST", WATCHER_TOKEN), 2);
}

/// X-DELTA-TESTFIX-3, the negative control of the oracle above ("the watcher's token was never
/// made"): the store's template holds the key empty, so a token that was never made READS as
/// empty, and a read that fails - the key is not in the file, the file is gone - is an error,
/// never an empty value. `.unwrap_or_default().is_empty()` took all three for "never made".
#[test]
fn x_delta_testfix_3_a_secret_never_made_reads_empty_and_one_that_does_not_read_is_an_error() {
    use super::super::keychain::tests::{run_with, Counting};
    use super::super::secrets;
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(Counting::default());
    let (_run, _entered) = crate::ctx::begin(run_with(&keys, dir.path()));
    let mut cfg = CtlConfig::default();
    secrets::init(&mut cfg, true).expect("secrets init");
    a_configured_local_store(&mut cfg);
    assert_eq!(
        secrets::get(&cfg, "trial/watcher.control_token").expect("the template's key"),
        "",
        "never made: the key is there, empty"
    );
    let e = secrets::get(&cfg, "trial/watcher.no_such_key").expect_err("a key the file lacks");
    assert!(format!("{e:#}").contains("no `no_such_key`"), "{e:#}");
    let file = secrets::clone_dir(&cfg).join("trial/watcher.yaml.age");
    std::fs::remove_file(&file).expect("the template's file was there");
    let e = secrets::get(&cfg, "trial/watcher.control_token").expect_err("a file that is gone");
    assert!(format!("{e:#}").contains("watcher.yaml.age"), "{e:#}");
}

/// C2-18: azctl's token is refused right after the database was made. The error says the database
/// was made and what to run; the re-run finds the database (Turso answers 409 to making it
/// again), makes the token and finishes the rest. Before, the re-run was told "connect it
/// instead" and the operator had to mint the tokens by hand.
#[tokio::test]
async fn c2_18_a_turso_create_that_stopped_before_the_token_picks_the_database_up_on_the_rerun() {
    use super::super::keychain::tests::{run_with, Counting};
    use super::super::secrets;
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(Counting::default());
    let (_run, _entered) = crate::ctx::begin(run_with(&keys, dir.path()));
    let mut cfg = CtlConfig::default();
    secrets::init(&mut cfg, true).expect("secrets init");
    a_configured_local_store(&mut cfg);
    let api = Arc::new(PlatformApi::default());
    api.ctl_refusals.store(1, SeqCst);
    let server = api.serve();
    let p = azlin_token::upkeep::TursoPlatform {
        base: Some(server.base.clone()),
        ..platform()
    };
    let url = format!("libsql://{HOST}");

    let e = turso_create(&mut cfg, "trial", &p, "default", false)
        .await
        .expect_err("azctl's token was refused");
    let said = format!("{e:#}");
    assert!(said.contains("no token for the database"), "{said}");
    let half = e
        .downcast_ref::<out::HalfDone>()
        .expect("C2-18: the database was made, the error says so");
    assert_eq!(half.completed.len(), 1, "{:?}", half.completed);
    assert!(
        half.completed[0].contains("made the database"),
        "{:?}",
        half.completed
    );
    assert!(half.next.is_some(), "{half:?}");
    assert_eq!(cfg.env_config("trial").turso_url, None, "not connected yet");
    assert_eq!(keys.held("trial/turso-token"), None);

    let done = turso_create(&mut cfg, "trial", &p, "default", false)
        .await
        .expect("C2-18: the re-run was refused with 409");
    assert_eq!(done.result["database"], "azlin-trial");
    assert_eq!(
        cfg.env_config("trial").turso_url.as_deref(),
        Some(url.as_str())
    );
    assert_eq!(
        keys.held("trial/turso-token").as_deref(),
        Some("ctl-token-1")
    );
    assert_eq!(
        secrets::get(&cfg, "trial/token-server.control_token").unwrap(),
        "ctl-token-1"
    );
    assert_eq!(
        secrets::get(&cfg, "trial/watcher.control_token").unwrap(),
        "watcher-token-1"
    );
    assert_eq!(
        asked(&server, "POST", CTL_TOKEN),
        2,
        "one refused, one made"
    );
    assert_eq!(asked(&server, "GET", DESCRIBE), 1);
}

/// C2-18: a database of that name is used as it is only when this environment is not connected to
/// another one, and only when Turso tells its address. Else the old answer stands (connect it
/// yourself), nothing was changed and no token was made for a database that may be somebody else's.
#[tokio::test]
async fn c2_18_a_database_of_that_name_is_not_taken_over_another_connection_or_an_unknown_address()
{
    use super::super::keychain::tests::{run_with, Counting};
    use super::super::secrets;
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(Counting::default());
    let (_run, _entered) = crate::ctx::begin(run_with(&keys, dir.path()));
    let mut cfg = CtlConfig::default();
    secrets::init(&mut cfg, true).expect("secrets init");
    let api = Arc::new(PlatformApi::default());
    api.made.store(true, SeqCst);
    let server = api.serve();
    let p = azlin_token::upkeep::TursoPlatform {
        base: Some(server.base.clone()),
        ..platform()
    };

    // connected to another database
    cfg.set("envs.trial.turso_url", "libsql://elsewhere-acme.turso.io")
        .unwrap();
    let e = turso_create(&mut cfg, "trial", &p, "default", false)
        .await
        .expect_err("trial is connected to another database");
    let said = format!("{e:#}");
    assert_eq!(out::kind_of(&e), out::REFUSED, "{said}");
    assert!(
        said.contains("libsql://elsewhere-acme.turso.io") && said.contains("connect it instead"),
        "{said}"
    );
    assert!(
        e.downcast_ref::<out::HalfDone>().is_none(),
        "nothing was done: {said}"
    );

    // Turso does not tell the address
    cfg.set("envs.trial.turso_url", "").unwrap();
    api.hides_it.store(true, SeqCst);
    let e = turso_create(&mut cfg, "trial", &p, "default", false)
        .await
        .expect_err("no address");
    let said = format!("{e:#}");
    assert_eq!(out::kind_of(&e), out::REFUSED, "{said}");
    assert!(said.contains("does not tell its address"), "{said}");

    assert_eq!(
        asked(&server, "POST", CTL_TOKEN),
        0,
        "no token for a database not taken"
    );
    assert_eq!(asked(&server, "POST", WATCHER_TOKEN), 0);
    assert_eq!(keys.held("trial/turso-token"), None);
    assert!(secrets::get(&cfg, "trial/token-server.control_url").is_err());
}

// ---- X-DELTA-OPS-CMD-22: a database of that name is not taken from under another environment ----

/// A run with a secrets store, a Platform API stand-in and the production-named database `azlin-
/// trial` of `acme`; `made`: it exists at Turso already.
async fn turso_world(
    made: bool,
) -> (
    tempfile::TempDir,
    Arc<super::super::keychain::tests::Counting>,
    CtlConfig,
    Arc<PlatformApi>,
    StubServer,
    azlin_token::upkeep::TursoPlatform,
) {
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(super::super::keychain::tests::Counting::default());
    let api = Arc::new(PlatformApi::default());
    api.made.store(made, SeqCst);
    let server = api.serve();
    let p = azlin_token::upkeep::TursoPlatform {
        base: Some(server.base.clone()),
        ..platform()
    };
    (dir, keys, CtlConfig::default(), api, server, p)
}

/// The live environment is connected to the database named `azlin-trial` here (a production
/// database named by hand into a trial setup): `trial`, not connected to anything, was given it -
/// Turso answered 409, the address was read, and only `trial`'s OWN connection was compared. It
/// minted a token that never ends for it, kept seven secrets under `trial/` and said so after.
#[tokio::test]
async fn x_delta_ops_cmd_22_a_database_another_environment_is_connected_to_is_not_adopted() {
    use super::super::keychain::tests::run_with;
    use super::super::secrets;
    let (dir, keys, mut cfg, _api, server, p) = turso_world(true).await;
    let (_run, _entered) = crate::ctx::begin(run_with(&keys, dir.path()));
    secrets::init(&mut cfg, true).expect("secrets init");
    let there = format!("libsql://{HOST}");
    cfg.set("envs.live.turso_url", &there).unwrap();

    // the plan says no before anything is asked of the person
    let e = turso_create(&mut cfg, "trial", &p, "default", true)
        .await
        .expect_err("the plan refuses what the run refuses");
    let said = format!("{e:#}");
    assert_eq!(out::kind_of(&e), out::REFUSED, "{said}");
    assert!(
        said.contains("live") && said.contains("control database"),
        "{said}"
    );
    // and so does the run, before a token is made
    let e = turso_create(&mut cfg, "trial", &p, "default", false)
        .await
        .expect_err("X-DELTA-OPS-CMD-22: live's database was adopted by trial");
    let said = format!("{e:#}");
    assert_eq!(out::kind_of(&e), out::REFUSED, "{said}");
    assert!(said.contains("live"), "{said}");
    assert_eq!(
        asked(&server, "POST", CTL_TOKEN),
        0,
        "no token for another environment's database"
    );
    assert_eq!(asked(&server, "POST", WATCHER_TOKEN), 0);
    assert_eq!(
        cfg.env_config("trial").turso_url,
        None,
        "trial was not connected to it"
    );
    assert_eq!(keys.held("trial/turso-token"), None);
    assert!(secrets::get(&cfg, "trial/token-server.control_url").is_err());
}

/// The plan asks Turso whether the name is taken, and says so: a database that exists is used as
/// it is when no other environment uses it; one that does not exist is made.
#[tokio::test]
async fn x_delta_ops_cmd_22_the_plan_asks_turso_and_names_an_existing_database() {
    use super::super::keychain::tests::run_with;
    let (dir, keys, mut cfg, api, server, p) = turso_world(true).await;
    let (_run, _entered) = crate::ctx::begin(run_with(&keys, dir.path()));
    let plan = turso_create(&mut cfg, "trial", &p, "default", true)
        .await
        .expect("a plan");
    assert!(
        plan.warnings
            .iter()
            .any(|w| w.contains("exists already") && w.contains("used as it is")),
        "{:?}",
        plan.warnings
    );
    assert_eq!(asked(&server, "GET", DESCRIBE), 1);
    assert_eq!(asked(&server, "POST", MAKE), 0, "a plan makes nothing");
    // Turso knows no such database: nothing to warn of
    api.hides_it.store(true, SeqCst);
    let plan = turso_create(&mut cfg, "trial", &p, "default", true)
        .await
        .expect("a plan");
    assert!(
        !plan.warnings.iter().any(|w| w.contains("exists already")),
        "{:?}",
        plan.warnings
    );
}

/// An environment that is connected to a database has it replaced by a new one, with the seven
/// secrets kept for the old: no word in the plan. It is refused now, before Turso is asked to
/// make anything (a database made for nothing is billed).
#[tokio::test]
async fn x_delta_ops_cmd_22_an_environment_connected_elsewhere_is_not_given_a_new_database() {
    use super::super::keychain::tests::run_with;
    use super::super::secrets;
    let (dir, keys, mut cfg, api, server, p) = turso_world(false).await;
    let (_run, _entered) = crate::ctx::begin(run_with(&keys, dir.path()));
    secrets::init(&mut cfg, true).expect("secrets init");
    api.hides_it.store(true, SeqCst);
    cfg.set("envs.trial.turso_url", "libsql://elsewhere-acme.turso.io")
        .unwrap();
    for dry_run in [true, false] {
        let e = turso_create(&mut cfg, "trial", &p, "default", dry_run)
            .await
            .expect_err("trial is connected to another database");
        let said = format!("{e:#}");
        assert_eq!(out::kind_of(&e), out::REFUSED, "{said}");
        assert!(
            said.contains("libsql://elsewhere-acme.turso.io") && said.contains("would replace"),
            "{said}"
        );
    }
    assert_eq!(
        asked(&server, "POST", MAKE),
        0,
        "X-DELTA-OPS-CMD-22: a database was made for it"
    );
    assert_eq!(
        cfg.env_config("trial").turso_url.as_deref(),
        Some("libsql://elsewhere-acme.turso.io")
    );
    assert!(secrets::get(&cfg, "trial/token-server.control_url").is_err());
}

/// azctl's own token is made once. A keychain that could not be read was taken for "none kept",
/// and another full-access token that never ends was made for the database.
#[tokio::test]
async fn x_delta_ops_cmd_22_a_kept_token_that_did_not_read_is_not_made_again() {
    use super::super::keychain::tests::{run_with, LOCKED};
    use super::super::secrets;
    let (dir, keys, mut cfg, _api, server, p) = turso_world(false).await;
    let (_run, _entered) = crate::ctx::begin(run_with(&keys, dir.path()));
    secrets::init(&mut cfg, true).expect("secrets init");
    turso_create(&mut cfg, "trial", &p, "default", false)
        .await
        .expect("the first run");
    assert_eq!(asked(&server, "POST", CTL_TOKEN), 1);
    keys.lock_up_item(Some("trial/turso-token"));
    let e = turso_create(&mut cfg, "trial", &p, "default", false)
        .await
        .expect_err("the kept token cannot be read");
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    assert_eq!(
        asked(&server, "POST", CTL_TOKEN),
        1,
        "X-DELTA-OPS-CMD-22: another token that never ends was made"
    );
    keys.lock_up_item(None);
    turso_create(&mut cfg, "trial", &p, "default", false)
        .await
        .expect("the run again");
    assert_eq!(
        asked(&server, "POST", CTL_TOKEN),
        1,
        "the kept token is kept"
    );
}

/// ARCH29 C4 (W4b): the GitHub token is kept after a strict read of its entry: a keychain that
/// cannot read it keeps the token it holds (the blind `set` wrote over it).
#[test]
fn arch29_c4_the_github_token_is_kept_only_after_the_keychain_read_its_entry() {
    use super::super::keychain::tests::{run_with, Counting, LOCKED};
    use super::super::keychain::KeyStore;
    let dir = tempfile::tempdir().unwrap();
    let store = std::sync::Arc::new(Counting::default());
    let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
    let name = super::super::github::TOKEN_SECRET;
    store.set(name, "the-old-token").unwrap();
    store.lock_up_item(Some(name));
    let e = ci_token_set("a-new-token").expect_err("the entry did not read");
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    assert_eq!(store.held(name).as_deref(), Some("the-old-token"));
    store.lock_up_item(None);
    ci_token_set("a-new-token").unwrap();
    assert_eq!(store.held(name).as_deref(), Some("a-new-token"));
}
