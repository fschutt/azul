//! The Workers of the local stack under `wrangler dev`: where each lives, the secrets of its
//! `.dev.vars` and the settings of its `--var`s (the stack's own keys, the sandbox's test keys),
//! and the command line that runs it.

use std::path::Path;

use serde_json::json;

use super::*;

/// What the stack hands the Workers, as a test makes it up.
fn inputs() -> Inputs {
    Inputs {
        control_url: "http://127.0.0.1:8080".into(),
        control_token: "ey.control.rw".into(),
        token_url: "http://127.0.0.1:8081".into(),
        token_master: "bWFzdGVy".into(),
        issuer_keys: r#"{"1TB":{"2026":"k"}}"#.into(),
        issuer_year: 2026,
        webhook_secret: "whsec_abc".into(),
        cash: Some((
            "cash_key".into(),
            r#"{"name":"Azlin local test environment"}"#.into(),
        )),
        acme: None,
        sandbox_keys: Some(json!({"providers": {
            "fake-stripe": {
                "secret_key": "sk_test_1", "webhook_secret": "whsec_s", "api": "http://127.0.0.1:8784/stripe",
                "publishable_key": "pk_test_1", "fields_page": "http://127.0.0.1:8784/stripe/fields"
            },
            "fake-ebanx": {
                "secret_key": "ik_1", "webhook_secret": "tok_e", "api": "http://127.0.0.1:8784/ebanx",
                "methods": ["pix", "boleto"], "jws_key": "MIIB", "jws_kid": "kid-1"
            }
        }})),
        hook_url: "http://127.0.0.1:8799".into(),
        apps_db_url: "http://127.0.0.1:8082".into(),
        apps_db_token: "ey.apps.rw".into(),
    }
}

fn has(vars: &[(String, String)], name: &str, value: &str) -> bool {
    vars.iter().any(|(n, v)| n == name && v == value)
}

#[test]
fn the_token_workers_secrets_are_the_stacks_own_and_its_settings_name_the_sandbox() {
    let text = dev_vars(Worker::Token, &inputs()).unwrap();
    for line in [
        "CONTROL_URL='http://127.0.0.1:8080'",
        "CONTROL_TOKEN='ey.control.rw'",
        "TOKEN_MASTER='bWFzdGVy'",
        r#"ISSUER_KEYS='{"1TB":{"2026":"k"}}'"#,
        "WEBHOOK_SECRET='whsec_abc'",
        "CASH_KEY='cash_key'",
        "PROVIDER_FAKE_STRIPE_SECRET_KEY='sk_test_1'",
        "PROVIDER_FAKE_STRIPE_WEBHOOK_SECRET='whsec_s'",
        "PROVIDER_FAKE_EBANX_JWS_KEY='MIIB'",
    ] {
        assert!(text.lines().any(|l| l == line), "{line} in\n{text}");
    }
    assert!(
        !text.contains("ACME_ACCOUNT_KEY"),
        "no CA's key without one"
    );
    let vars = worker_vars(Worker::Token, &inputs());
    assert!(has(&vars, "BASE_URL", "http://127.0.0.1:8081"));
    assert!(has(&vars, "DEV", "1"));
    assert!(has(&vars, "LONG_LIVED", "0"));
    assert!(has(&vars, "ISSUER_YEAR", "2026"));
    assert!(
        has(&vars, "PROVIDERS", "fake-ebanx:test,fake-stripe:test"),
        "{vars:?}"
    );
    assert!(has(
        &vars,
        "PROVIDER_FAKE_STRIPE_API",
        "http://127.0.0.1:8784/stripe"
    ));
    assert!(has(&vars, "PROVIDER_FAKE_STRIPE_PUBLIC", "pk_test_1"));
    assert!(has(
        &vars,
        "PROVIDER_FAKE_STRIPE_FIELDS_PAGE",
        "http://127.0.0.1:8784/stripe/fields"
    ));
    assert!(has(&vars, "PROVIDER_FAKE_EBANX_METHODS", "pix,boleto"));
    assert!(has(&vars, "PROVIDER_FAKE_EBANX_JWS_KID", "kid-1"));
    let mut bare = inputs();
    bare.sandbox_keys = None;
    let vars = worker_vars(Worker::Token, &bare);
    assert!(
        !vars.iter().any(|(n, _)| n == "PROVIDERS"),
        "no sandbox: no provider"
    );
}

#[test]
fn the_watcher_pages_the_test_webhook_and_meet_keeps_its_rooms_in_the_apps_database() {
    let w = dev_vars(Worker::Watcher, &inputs()).unwrap();
    for line in [
        "CONTROL_URL='http://127.0.0.1:8080'",
        "DISCORD_WEBHOOK='http://127.0.0.1:8799/discord/local'",
        "ALERT_WEBHOOK='http://127.0.0.1:8799/hook/local'",
        "ALERT_SECOND='always'",
        "HEALTHCHECKS_PING='http://127.0.0.1:8799/ping/local'",
    ] {
        assert!(w.lines().any(|l| l == line), "{line} in\n{w}");
    }
    assert!(has(
        &worker_vars(Worker::Watcher, &inputs()),
        "DOWN_SECS",
        "60"
    ));
    let m = dev_vars(Worker::Meet, &inputs()).unwrap();
    assert_eq!(
        m,
        "LIBSQL_URL='http://127.0.0.1:8082'\nLIBSQL_AUTH_TOKEN='ey.apps.rw'\n"
    );
    assert!(has(
        &worker_vars(Worker::Meet, &inputs()),
        "DOWNLOAD_URL",
        "https://azul.rs/"
    ));
}

#[test]
fn a_value_with_a_single_quote_cannot_go_into_dev_vars() {
    let mut i = inputs();
    i.control_token = "it's".into();
    let e = dev_vars(Worker::Watcher, &i).unwrap_err();
    assert!(e.contains("CONTROL_TOKEN"), "{e}");
}

#[test]
fn wrangler_runs_a_worker_on_its_port_with_its_state_and_its_settings() {
    let args = worker_args(
        8081,
        Path::new("/s/workers/token"),
        &[
            ("DEV".to_string(), "1".to_string()),
            ("BASE_URL".to_string(), "http://127.0.0.1:8081".to_string()),
        ],
    );
    assert_eq!(
        args,
        [
            "--ip",
            "127.0.0.1",
            "--port",
            "8081",
            "--persist-to",
            "/s/workers/token",
            "--test-scheduled",
            "--log-level",
            "info",
            "--var",
            "DEV:1",
            "--var",
            "BASE_URL:http://127.0.0.1:8081"
        ]
    );
    let (p, lead) = Runner::Npx("/opt/homebrew/bin/npx".into()).words();
    assert_eq!(p, Path::new("/opt/homebrew/bin/npx"));
    assert_eq!(
        lead,
        ["--yes", "wrangler@4.148.0", "dev"],
        "the pinned wrangler"
    );
    let (p, lead) = Runner::Wrangler("/c/node_modules/.bin/wrangler".into()).words();
    assert_eq!(p, Path::new("/c/node_modules/.bin/wrangler"));
    assert_eq!(lead, ["dev"]);
}

#[test]
fn each_worker_lives_in_its_folder_of_the_checkout_and_answers_on_its_own_path() {
    let c = Path::new("/c");
    assert_eq!(Worker::Token.dir(c), Path::new("/c/iso/azworker/token"));
    assert_eq!(Worker::Watcher.dir(c), Path::new("/c/iso/azworker/watcher"));
    assert_eq!(Worker::Meet.dir(c), Path::new("/c/cf-workers/meet"));
    assert_eq!(Worker::Token.health_path(), "/v1/tiers");
    assert_eq!(Worker::Watcher.health_path(), "/status.json");
    assert_eq!(Worker::Meet.health_path(), "/health");
    assert_eq!(Worker::Meet.process(), "worker-meet");
}

/// The runner: a wrangler on the PATH or in Homebrew's folders, else Node.js's npx there, which
/// fetches the pinned wrangler (no setting names them: Node.js is a program like git).
#[test]
fn the_runner_is_wrangler_else_npx_on_the_path_or_in_homebrew() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let dirs = vec![first.path().to_path_buf(), second.path().to_path_buf()];
    let is_file = |p: &std::path::Path| p.is_file();
    assert_eq!(Runner::find_in(&dirs, &is_file), None, "neither");
    std::fs::write(second.path().join("npx"), b"").unwrap();
    assert_eq!(
        Runner::find_in(&dirs, &is_file),
        Some(Runner::Npx(second.path().join("npx")))
    );
    std::fs::write(second.path().join("wrangler"), b"").unwrap();
    assert_eq!(
        Runner::find_in(&dirs, &is_file),
        Some(Runner::Wrangler(second.path().join("wrangler"))),
        "wrangler before npx"
    );
    std::fs::write(first.path().join("npx"), b"").unwrap();
    assert_eq!(
        Runner::find_in(&dirs, &is_file),
        Some(Runner::Wrangler(second.path().join("wrangler"))),
        "a wrangler anywhere wins over an npx"
    );
    let r = Runner::Npx(second.path().join("npx"));
    assert_eq!(
        r.dir(),
        Some(second.path()),
        "node beside it goes on the Worker's PATH"
    );
}
