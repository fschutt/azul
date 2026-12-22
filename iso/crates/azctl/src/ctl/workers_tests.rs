//! The cloud services' deploy from azctl: a Worker's settings as wrangler reads them with the
//! environment's own over them, its build as Cloudflare's modules, the upload's body, which of its
//! secrets are stored and held, and every Worker of the checkout read as a whole.

use super::*;

const WRANGLER: &str = r#"
name = "azlin-token"
main = "build/worker/shim.mjs"
compatibility_date = "2026-09-01"

[vars]
BASE_URL = "https://token.example.net"
MAP_KEYS = ""

[triggers]
crons = ["*/5 * * * *"]

[env.trial]
name = "azlin-token-trial"
vars = { BASE_URL = "https://token-trial.example.net", MAP_KEYS = "" }
routes = [{ pattern = "token-trial.example.net", custom_domain = true }, { pattern = "x.example.net/*", zone_name = "example.net" }]
"#;

#[test]
fn an_environments_section_wins_over_the_top_level_as_wrangler_reads_it() {
    let c = wrangler_config(WRANGLER, "trial").unwrap();
    assert_eq!(c.script, "azlin-token-trial");
    assert_eq!(c.main_module, "worker/shim.mjs");
    assert_eq!(c.compatibility_date, "2026-09-01");
    assert_eq!(c.vars["BASE_URL"], "https://token-trial.example.net");
    assert_eq!(c.crons, vec!["*/5 * * * *".to_string()]);
    // only the custom domains: a route pattern is no address the Worker owns
    assert_eq!(c.domains, vec!["token-trial.example.net".to_string()]);
    assert!(c.own_section);
    // an environment without its own section reads the top level, another environment's script:
    // it is marked, and nothing is deployed for it
    let top = wrangler_config(WRANGLER, "nowhere").unwrap();
    assert_eq!(top.script, "azlin-token");
    assert!(top.domains.is_empty());
    assert!(!top.own_section);
}

#[test]
fn the_environments_own_settings_override_the_file_and_a_domain_replaces_its_addresses() {
    let base = wrangler_config(WRANGLER, "trial").unwrap();
    let mut o = BTreeMap::new();
    o.insert("CHALLENGE_ZONE".to_string(), "acme.example.org".to_string());
    o.insert(
        "BASE_URL".to_string(),
        "https://token.example.org".to_string(),
    );
    o.insert(DOMAIN_KEY.to_string(), "Token.Example.org.".to_string());
    // a name that is no setting is not sent
    o.insert("lower".to_string(), "x".to_string());
    let c = with_overrides(base, &o);
    assert_eq!(c.vars["CHALLENGE_ZONE"], "acme.example.org");
    assert_eq!(c.vars["BASE_URL"], "https://token.example.org");
    assert_eq!(c.domains, vec!["token.example.org".to_string()]);
    assert!(!c.vars.contains_key("lower"));
}

#[test]
fn setting_names_are_upper_case_words() {
    assert!(is_var_name("PROVIDERS"));
    assert!(is_var_name("PROVIDER_STRIPE_PUBLIC"));
    assert!(!is_var_name("providers"));
    assert!(!is_var_name("_X"));
    assert!(!is_var_name(""));
    assert!(!is_var_name("A-B"));
}

#[test]
fn a_build_folder_becomes_its_modules_by_their_names_and_types() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("worker")).unwrap();
    std::fs::write(
        dir.path().join("worker/shim.mjs"),
        b"import './../index.js';",
    )
    .unwrap();
    std::fs::write(dir.path().join("index.js"), b"export {}").unwrap();
    std::fs::write(dir.path().join("index_bg.wasm"), b"\0asm").unwrap();
    std::fs::write(dir.path().join("README.txt"), b"not loaded").unwrap();
    let m = bundle_modules(dir.path(), "worker/shim.mjs").unwrap();
    let names: Vec<&str> = m.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(names, vec!["index.js", "index_bg.wasm", "worker/shim.mjs"]);
    assert_eq!(m[1].content_type, "application/wasm");
    assert_eq!(m[2].content_type, "application/javascript+module");
    // a folder without the main module is no build of this Worker
    assert!(bundle_modules(dir.path(), "worker/other.mjs").is_err());
    // the same files make the same fingerprint, another file another
    let id = build_id(&m);
    assert_eq!(id.len(), 12);
    assert_eq!(
        build_id(&bundle_modules(dir.path(), "worker/shim.mjs").unwrap()),
        id
    );
    std::fs::write(dir.path().join("index.js"), b"export { x }").unwrap();
    assert_ne!(
        build_id(&bundle_modules(dir.path(), "worker/shim.mjs").unwrap()),
        id
    );
}

#[test]
fn the_upload_names_its_main_module_keeps_the_secrets_and_carries_the_build() {
    let c = wrangler_config(WRANGLER, "trial").unwrap();
    let meta = metadata(&c, "abc123");
    assert_eq!(meta["main_module"], "worker/shim.mjs");
    assert_eq!(meta["compatibility_date"], "2026-09-01");
    assert_eq!(meta["keep_bindings"], json!(["secret_text", "secret_key"]));
    let bindings = meta["bindings"].as_array().unwrap();
    assert!(bindings.iter().all(|b| b["type"] == "plain_text"));
    assert!(bindings
        .iter()
        .any(|b| b["name"] == BUILD_VAR && b["text"] == "abc123"));
    // what a deployed Worker's settings answer names that build again
    assert_eq!(deployed_build(&meta).as_deref(), Some("abc123"));
}

#[test]
fn the_upload_body_is_one_part_per_module_after_the_metadata() {
    let modules = vec![Module {
        name: "worker/shim.mjs".to_string(),
        content_type: "application/javascript+module",
        bytes: b"export default {}".to_vec(),
    }];
    let body = String::from_utf8(multipart(
        "B",
        &json!({"main_module": "worker/shim.mjs"}),
        &modules,
    ))
    .unwrap();
    let meta_at = body.find("name=\"metadata\"").unwrap();
    let module_at = body
        .find("name=\"worker/shim.mjs\"; filename=\"worker/shim.mjs\"")
        .unwrap();
    assert!(meta_at < module_at);
    assert!(
        body.contains("Content-Type: application/javascript+module\r\n\r\nexport default {}\r\n")
    );
    assert!(body.starts_with("--B\r\n"));
    assert!(body.ends_with("--B--\r\n"));
}

#[test]
fn a_secret_is_stored_when_its_key_has_a_value_and_held_when_cloudflare_names_it() {
    let stored = "webhook_secret: \"whsec_1\"\ncash_key: \"\"\n";
    let held = vec!["WEBHOOK_SECRET".to_string(), "CASH_KEY".to_string()];
    let rows = secret_rows(Worker::TokenServer, Some(stored), Some(&held));
    let row = |var: &str| rows.iter().find(|r| r.var == var).unwrap().clone();
    assert!(row("WEBHOOK_SECRET").stored);
    assert_eq!(row("WEBHOOK_SECRET").at_cloudflare, Some(true));
    // an empty value is no value
    assert!(!row("CASH_KEY").stored);
    assert_eq!(row("TOKEN_MASTER").at_cloudflare, Some(false));
    // not asked: neither yes nor no
    let rows = secret_rows(Worker::Watcher, None, None);
    assert!(rows.iter().all(|r| !r.stored && r.at_cloudflare.is_none()));
    assert!(rows.iter().any(|r| r.var == "HEALTHCHECKS_PING"));
}

#[test]
fn the_workers_go_by_their_secrets_store_names() {
    assert_eq!(Worker::parse("token"), Some(Worker::TokenServer));
    assert_eq!(Worker::parse("token-server"), Some(Worker::TokenServer));
    assert_eq!(Worker::parse("watcher"), Some(Worker::Watcher));
    assert_eq!(Worker::parse("meet"), None);
    for w in Worker::ALL {
        assert_eq!(Worker::parse(w.name()), Some(w));
        assert_eq!(w.target().worker, w.folder());
    }
}

/// The Workers' settings built into azctl read: each names a script per environment and a main
/// module, with no checkout of the source.
#[test]
fn every_workers_built_in_settings_read_for_trial_and_live() {
    for w in Worker::ALL {
        for env in ["trial", "live"] {
            let c = wrangler_config(wrangler_text(w), env).unwrap();
            assert!(!c.script.is_empty(), "{w:?} {env}");
            assert_eq!(c.main_module, "worker/shim.mjs", "{w:?} {env}");
            assert!(!c.crons.is_empty(), "{w:?} {env}");
        }
    }
}

/// A setting the screens write lands in the environment's Worker settings and comes back over
/// the file; a blank one is gone again.
#[test]
fn a_worker_setting_set_through_the_configuration_overrides_and_a_blank_one_goes() {
    let mut cfg = CtlConfig::default();
    cfg.set(
        "envs.trial.worker_vars.token-server.CHALLENGE_ZONE",
        "acme.example.org",
    )
    .unwrap();
    cfg.set("envs.trial.worker_vars.token.PROVIDERS", "stripe:test")
        .unwrap();
    let s = cfg.env_config("trial").worker_settings("token-server");
    assert_eq!(s["CHALLENGE_ZONE"], "acme.example.org");
    assert_eq!(s["PROVIDERS"], "stripe:test");
    assert!(cfg.set("envs.trial.worker_vars.meet.X", "1").is_err());
    assert!(cfg
        .set("envs.trial.worker_vars.watcher.lower", "1")
        .is_err());
    cfg.set("envs.trial.worker_vars.token-server.PROVIDERS", "")
        .unwrap();
    cfg.set("envs.trial.worker_vars.token-server.CHALLENGE_ZONE", " ")
        .unwrap();
    assert!(cfg.env_config("trial").worker_vars.is_empty());
}

/// M03: the token server's rate limits across isolates are the environment's own bindings
/// (wrangler does not inherit them), uploaded with the Worker; every environment of the built-in
/// settings names both, and a configuration without them is named short of them.
#[test]
fn the_rate_limits_are_each_environments_own_and_go_up_with_the_worker() {
    let text = format!(
        "{WRANGLER}\n[[ratelimits]]\nname = \"RATE_STRICT\"\nnamespace_id = \"1\"\nsimple = {{ limit = 10, period = 60 }}\n\n[env.live]\nname = \"azlin-token\"\n\n[[env.trial.ratelimits]]\nname = \"RATE_GRANT\"\nnamespace_id = \"22\"\nsimple = {{ limit = 60, period = 60 }}\n"
    );
    let trial = wrangler_config(&text, "trial").unwrap();
    let names: Vec<&str> = trial.rate_limits.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        ["RATE_GRANT"],
        "the section's own, not the top level's"
    );
    assert_eq!(trial.rate_limits[0].namespace_id, "22");
    assert_eq!(
        (trial.rate_limits[0].limit, trial.rate_limits[0].period),
        (60, 60)
    );
    assert!(
        wrangler_config(&text, "live")
            .unwrap()
            .rate_limits
            .is_empty(),
        "a section without them has none"
    );
    assert_eq!(
        missing_rate_limits(Worker::TokenServer, &trial),
        ["RATE_STRICT"]
    );
    assert!(missing_rate_limits(Worker::Watcher, &trial).is_empty());
    let meta = metadata(&trial, "abc123");
    let bound: Vec<&Value> = meta["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["type"] == "ratelimit")
        .collect();
    assert_eq!(bound.len(), 1, "{meta}");
    assert_eq!(bound[0]["name"], "RATE_GRANT");
    assert_eq!(bound[0]["namespace_id"], "22");
    assert_eq!(bound[0]["simple"], json!({"limit": 60, "period": 60}));
    for env in ["trial", "live", "local"] {
        let c = wrangler_config(wrangler_text(Worker::TokenServer), env).unwrap();
        assert!(
            missing_rate_limits(Worker::TokenServer, &c).is_empty(),
            "{env}: {:?}",
            c.rate_limits
        );
    }
    let classes: Vec<&str> = azlin_token::limits::CLASSES
        .iter()
        .map(|c| c.binding())
        .collect();
    assert_eq!(classes, TOKEN_RATE_LIMITS);
}

/// A build of a Worker that can be uploaded: its main module and one more file.
fn a_bundle(dir: &Path) -> PathBuf {
    let b = dir.join("bundle");
    std::fs::create_dir_all(b.join("worker")).unwrap();
    std::fs::write(b.join("worker/shim.mjs"), b"import '../index.js';").unwrap();
    std::fs::write(b.join("index.js"), b"export {}").unwrap();
    b
}

/// A Cloudflare that takes every call, and the variables of a trial run whose provider API it is,
/// with the account and the token.
fn stand_in_cloudflare() -> (
    super::super::stub_http::StubServer,
    Vec<(&'static str, String)>,
) {
    use super::super::stub_http::{Reply, StubServer};
    let server = StubServer::start(|_| {
        Reply::json(200, json!({ "success": true, "errors": [], "result": {} }))
    });
    let vars = vec![
        ("AZLIN_PROVIDER_API", server.base.clone()),
        (
            "AZLIN_SECRET_TRIAL_CLOUDFLARE_TOKEN",
            "cf-token".to_string(),
        ),
        (
            "AZLIN_SECRET_TRIAL_CLOUDFLARE_ACCOUNT_ID",
            "acc1".to_string(),
        ),
    ];
    (server, vars)
}

/// ARCH27 C44 (M51), REVIEW28 C2-TS1: the Workers read the control database without the schema
/// check, on purpose (an older one keeps running while a rollout moves through it), so the order
/// is what keeps a Worker from reading a database older than it: azctl brings the database to its
/// schema (or refuses a newer one) before it uploads the Worker of the same build. Deployed
/// against a database a newer build made, nothing reaches Cloudflare; against one at this build's
/// schema the upload is the first thing that does. (The test read the positions of three strings
/// in `deploy`'s source and passed when the gate's result was dropped.)
#[test]
fn c44_a_worker_goes_up_only_after_the_control_database_has_this_builds_schema() {
    use super::super::schema::VERSION;
    let (cloudflare, vars) = stand_in_cloudflare();
    let dir = tempfile::tempdir().unwrap();
    let bundle = a_bundle(dir.path());
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let mut cfg = CtlConfig::default();
        cfg.set("envs.trial.turso_url", &ctl.url).unwrap();
        let admitted = crate::ctl::command_spec::admitted_for_test();

        // a database a newer build made: refused, and nothing was sent anywhere
        ctl.client
            .execute(
                "update schema_meta set version = ?",
                azlin_proto::args![VERSION + 1],
            )
            .await
            .unwrap();
        let e = deploy(
            &admitted,
            &cfg,
            "trial",
            Worker::TokenServer,
            Some(bundle.clone()),
            false,
        )
        .await
        .expect_err("C44: a Worker was deployed against a database newer than the build");
        assert!(format!("{e:#}").contains("newer"), "{e:#}");
        assert!(
            cloudflare.seen().is_empty(),
            "C44: the Worker went up before the schema was checked: {:?}",
            cloudflare.seen()
        );

        // at this build's schema: the upload comes first, then the schedule and the address
        ctl.client
            .execute(
                "update schema_meta set version = ?",
                azlin_proto::args![VERSION],
            )
            .await
            .unwrap();
        let done = deploy(
            &admitted,
            &cfg,
            "trial",
            Worker::TokenServer,
            Some(bundle.clone()),
            false,
        )
        .await
        .expect("a database at this build's schema");
        assert_eq!(done.result["script"], "azlin-token-trial");
        let seen = cloudflare.seen();
        assert!(
            seen.len() >= 3,
            "the upload, the schedule, the address: {seen:?}"
        );
        assert_eq!(seen[0].method, "PUT");
        assert_eq!(
            seen[0].path, "/cloudflare/accounts/acc1/workers/scripts/azlin-token-trial",
            "the upload is the first thing that reaches Cloudflare"
        );
        assert!(
            seen[0]
                .header("content-type")
                .is_some_and(|c| c.starts_with("multipart/form-data; boundary=azctl-")),
            "{:?}",
            seen[0].headers
        );
        assert_eq!(seen[0].header("authorization"), Some("Bearer cf-token"));
        assert!(
            String::from_utf8_lossy(&seen[0].body).contains("worker/shim.mjs"),
            "the build's modules are the body"
        );
    });
}

/// REVIEW28 C2-11 (c): `workers::upload` built its own URL and client, so the recordings
/// (`AZLIN_PROVIDER_FIXTURES`) answered the schedule and address calls of a deploy while the bundle
/// went to the API (or the stand-in) the shell named. Now the upload is a call of the same `Api`:
/// under recordings with none for it, the deploy stops there and nothing is sent.
#[test]
fn c2_11_a_deploy_under_recordings_uploads_nothing() {
    let (cloudflare, mut vars) = stand_in_cloudflare();
    let dir = tempfile::tempdir().unwrap();
    let bundle = a_bundle(dir.path());
    let recordings = dir.path().join("recordings");
    std::fs::create_dir_all(&recordings).unwrap();
    vars.push(("AZLIN_PROVIDER_FIXTURES", recordings.display().to_string()));
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let mut cfg = CtlConfig::default();
        cfg.set("envs.trial.turso_url", &ctl.url).unwrap();
        let admitted = crate::ctl::command_spec::admitted_for_test();
        let e = deploy(
            &admitted,
            &cfg,
            "trial",
            Worker::TokenServer,
            Some(bundle),
            false,
        )
        .await
        .expect_err("no recording of the upload");
        assert!(format!("{e:#}").contains("no fixture for PUT"), "{e:#}");
        assert!(
            cloudflare.seen().is_empty(),
            "C2-11: the bundle was uploaded to the API under recordings: {:?}",
            cloudflare.seen()
        );
    });
}

/// ENTERPRISE27 n14: the public status page read Turso on every hit; its cache-control does not
/// make the edge cache a Worker's own answer. The watcher asks the edge cache first, reads Turso
/// only on a miss and puts the answer (max-age 60) back.
#[test]
fn n14_the_status_page_is_answered_from_the_edge_cache_before_turso_is_read() {
    let src = include_str!("../../../../azworker/watcher/src/lib.rs");
    let fetch = src
        .split("async fn fetch(")
        .nth(1)
        .expect("the watcher's fetch handler");
    let get = fetch.find("cache.get(").expect("asks the cache");
    let db = fetch.find("db(&env)").expect("reads Turso");
    let put = fetch.find("cache.put(").expect("fills the cache");
    assert!(get < db && db < put, "cache, then Turso, then the cache");
    assert!(fetch.contains("max-age=60"), "the cache keeps it a minute");
}

/// REVIEW28 C6-20: a store that is not there, a file that is not there, a file that did not open
/// and a file that did are four states, in three answers: `cash_key` made a new key for the third.
#[test]
fn c6_20_a_stored_file_is_absent_failed_or_found() {
    use super::super::keychain::tests::{run_with, Counting, LOCKED};
    let dir = tempfile::tempdir().unwrap();
    let store = std::sync::Arc::new(Counting::default());
    let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
    let mut cfg = CtlConfig::default();
    assert_eq!(
        stored_file(&cfg, "trial", "token-server"),
        Read::Absent,
        "no secrets store: nothing is stored"
    );
    secrets::init(&mut cfg, true).expect("secrets init");
    assert_eq!(
        stored_file(&cfg, "nowhere", "token-server"),
        Read::Absent,
        "a store with no such file"
    );
    secrets::set(&cfg, "trial/token-server.webhook_secret", "whsec_1").unwrap();
    match stored_file(&cfg, "trial", "token-server") {
        Read::Found(t) => assert!(t.contains("whsec_1"), "{t}"),
        other => panic!("the file that opens: {other:?}"),
    }
    store.lock_up(true);
    match stored_file(&cfg, "trial", "token-server") {
        Read::Failed(why) => assert!(why.contains(LOCKED), "{why}"),
        other => panic!("C6-20: a file whose key could not be read: {other:?}"),
    }
    store.lock_up(false);
    let repo = secrets::repo(&cfg, false).unwrap();
    std::fs::write(
        repo.join("trial").join("watcher.yaml.age"),
        "not an age file",
    )
    .unwrap();
    assert!(
        matches!(stored_file(&cfg, "trial", "watcher"), Read::Failed(_)),
        "a file that is no age file did not open"
    );
    assert_eq!(stored_text(&Read::Found("x".to_string())), Some("x"));
    assert_eq!(stored_text(&Read::Absent), None);
    assert_eq!(stored_text(&Read::Failed("why".to_string())), None);
}

/// C6-20: the Worker rows say why their secrets show as not stored when the stored file could
/// not be read, and a push does not go on with a plan made of nothing.
#[tokio::test]
async fn c6_20_a_worker_row_and_a_push_say_the_stored_file_could_not_be_read() {
    use super::super::keychain::tests::{run_with, Counting, LOCKED};
    let dir = tempfile::tempdir().unwrap();
    let store = std::sync::Arc::new(Counting::default());
    let io =
        run_with(&store, dir.path()).with_var("AZLIN_SECRET_TRIAL_CLOUDFLARE_ACCOUNT_ID", "acc1");
    let (_run, _entered) = crate::ctx::begin(io);
    let mut cfg = CtlConfig::default();
    secrets::init(&mut cfg, true).expect("secrets init");
    secrets::set(&cfg, "trial/token-server.webhook_secret", "whsec_1").unwrap();
    store.lock_up(true);
    let doc = status(&cfg, "trial").await;
    let row = doc
        .worker(Worker::TokenServer)
        .expect("the token server row");
    let why = row.problem.as_deref().expect("the row says why");
    assert!(why.contains(LOCKED), "{why}");
    let e = push_secrets(
        &crate::ctl::command_spec::admitted_for_test(),
        &cfg,
        "trial",
        Worker::TokenServer,
        true,
    )
    .await
    .expect_err("a plan made of an unread file");
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    assert_eq!(super::super::out::kind_of(&e), out::FAILED);
    store.lock_up(false);
    let doc = status(&cfg, "trial").await;
    let row = doc.worker(Worker::TokenServer).expect("the row");
    assert!(
        row.problem.as_deref().is_none_or(|p| !p.contains(LOCKED)),
        "{:?}",
        row.problem
    );
    assert!(row
        .secrets
        .iter()
        .any(|r| r.var == "WEBHOOK_SECRET" && r.stored));
}

/// X-DELTA-MONEY11-4: what AzCtl reads a drive row's MAC against (`Ctl::connect`) is what `golive worker deploy` sends - the built-in settings
/// with the environment's own over them - and none for an environment that deploys no token server of its own (the local stack's native
/// server holds its flag in its `token.json`; an environment `wrangler.toml` has no section for). Property: planning/architecture.md
/// section 2.4, the account plane (entitlements).
#[test]
fn x_delta_money11_4_the_deployed_requirement_is_what_the_deploy_sends() {
    let mut cfg = CtlConfig::default();
    for env in ["trial", "live"] {
        assert_eq!(
            deployed_drive_mac_setting(&cfg, env).unwrap().as_deref(),
            Some("1"),
            "{env}: the built-in value"
        );
    }
    assert_eq!(
        deployed_drive_mac_setting(&cfg, "dev").unwrap(),
        None,
        "the local stack"
    );
    assert_eq!(
        deployed_drive_mac_setting(&cfg, "staging").unwrap(),
        None,
        "an environment wrangler.toml has no section for"
    );
    cfg.set(
        "envs.trial.worker_vars.token-server.DRIVE_MAC_REQUIRED",
        "0",
    )
    .unwrap();
    assert_eq!(
        deployed_drive_mac_setting(&cfg, "trial")
            .unwrap()
            .as_deref(),
        Some("0"),
        "the environment's own setting is what it deploys"
    );
    assert_eq!(
        deployed_drive_mac_setting(&cfg, "live").unwrap().as_deref(),
        Some("1"),
        "and only its own"
    );
}

/// X-DELTA-MONEY11-2, the go-live check. Property (planning/architecture.md section 2.4, the account plane: entitlements): the token server
/// that goes live holds the requirement that a drive row carries its MAC. Every environment of the built-in settings ships it on (the
/// file's values, read as the Worker reads them); a live deploy of a token server whose `DRIVE_MAC_REQUIRED` is off, absent or mistyped is
/// refused before anything is sent, a trial's plan says so instead, and another Worker has none of it.
#[test]
fn x_delta_money11_2_live_is_not_deployed_without_the_mac_requirement() {
    for env in ["trial", "live", "local"] {
        let c = wrangler_config(wrangler_text(Worker::TokenServer), env).unwrap();
        assert_eq!(
            c.vars.get("DRIVE_MAC_REQUIRED").map(String::as_str),
            Some("1"),
            "{env}: the built-in value"
        );
        assert_eq!(
            mac_requirement_problem(Worker::TokenServer, &c),
            None,
            "{env}"
        );
    }
    let shipped = wrangler_config(wrangler_text(Worker::TokenServer), "live").unwrap();
    refuse_live_without_mac_requirement("live", Worker::TokenServer, &shipped)
        .expect("live as shipped");
    for (what, setting) in [
        ("off", Some("0")),
        ("off, spelled out", Some("false")),
        ("mistyped", Some("yes")),
        ("empty", Some("")),
        ("absent", None),
    ] {
        let mut c = shipped.clone();
        match setting {
            Some(v) => c
                .vars
                .insert("DRIVE_MAC_REQUIRED".to_string(), v.to_string()),
            None => c.vars.remove("DRIVE_MAC_REQUIRED"),
        };
        let problem = mac_requirement_problem(Worker::TokenServer, &c)
            .unwrap_or_else(|| panic!("{what}: no problem named"));
        assert!(problem.contains("DRIVE_MAC_REQUIRED"), "{what}: {problem}");
        let e =
            refuse_live_without_mac_requirement("live", Worker::TokenServer, &c).expect_err(what);
        assert!(
            format!("{e:#}").contains("without its MAC requirement"),
            "{what}: {e:#}"
        );
        assert_eq!(
            super::super::out::kind_of(&e),
            out::NOT_CONFIGURED,
            "{what}"
        );
        // not live: the plan says it, nothing is refused; and no other Worker has the setting
        refuse_live_without_mac_requirement("trial", Worker::TokenServer, &c)
            .unwrap_or_else(|e| panic!("{what}: a trial is not refused: {e:#}"));
        assert_eq!(mac_requirement_problem(Worker::Watcher, &c), None, "{what}");
    }
}

/// X-DELTA-MONEY11-2, the plan: a trial whose own setting is off is deployed (it may hold rows from before the MACs) with the plan saying
/// that the requirement is off; as shipped the plan says nothing of it.
#[test]
fn x_delta_money11_2_a_trial_plan_names_the_mac_requirement_where_it_is_off() {
    let (_cloudflare, vars) = stand_in_cloudflare();
    let dir = tempfile::tempdir().unwrap();
    let bundle = a_bundle(dir.path());
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |_ctl| async move {
        let admitted = crate::ctl::command_spec::admitted_for_test();
        let mut cfg = CtlConfig::default();
        let plan = deploy(
            &admitted,
            &cfg,
            "trial",
            Worker::TokenServer,
            Some(bundle.clone()),
            true,
        )
        .await
        .expect("the plan as shipped");
        assert!(
            !plan.warnings.iter().any(|w| w.contains("MAC requirement")),
            "{:?}",
            plan.warnings
        );
        cfg.set(
            "envs.trial.worker_vars.token-server.DRIVE_MAC_REQUIRED",
            "0",
        )
        .unwrap();
        let plan = deploy(
            &admitted,
            &cfg,
            "trial",
            Worker::TokenServer,
            Some(bundle),
            true,
        )
        .await
        .expect("the plan with the requirement off");
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("MAC requirement") && w.contains("DRIVE_MAC_REQUIRED is off")),
            "{:?}",
            plan.warnings
        );
    });
}
