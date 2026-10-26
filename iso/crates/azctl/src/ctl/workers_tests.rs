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
