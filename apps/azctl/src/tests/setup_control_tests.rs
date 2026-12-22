//! The control database's screen without a window: the Platform API's facts as the run stores
//! them, the calls its buttons make and the secrets they hand over.

use super::*;
use crate::setup::{change_args, vars_for, SetupForms};

#[test]
fn the_servers_access_needs_all_three_facts_and_hands_them_over_as_one_object() {
    let _words = crate::l10n::in_english();
    assert!(platform_values("tok", "acme", "").is_err());
    assert!(platform_values(" ", "acme", "azlin-trial").is_err());
    let json = platform_values(" tok ", "acme", "azlin-trial").expect("all three");
    let v: serde_json::Value = serde_json::from_str(&json).expect("an object");
    assert_eq!(v["token-server.turso_api_token"], "tok");
    assert_eq!(v["token-server.turso_org"], "acme");
    assert_eq!(v["token-server.turso_database"], "azlin-trial");
    assert_eq!(suggested_database("live"), "azlin-live");
}

/// The Workers' access: one address and one token for both Workers, as names the status reports.
#[test]
fn the_workers_access_is_the_address_and_the_token_for_both_workers() {
    let _words = crate::l10n::in_english();
    assert!(workers_values("azlin-trial", "tok").is_err(), "no database address");
    assert!(workers_values("libsql://db-acme.turso.io", " ").is_err(), "no token");
    let json = workers_values(" libsql://db-acme.turso.io ", " tok ").expect("both");
    let v: serde_json::Value = serde_json::from_str(&json).expect("an object");
    for worker in ["token-server", "watcher"] {
        assert_eq!(v[format!("{worker}.control_url")], "libsql://db-acme.turso.io");
        assert_eq!(v[format!("{worker}.control_token")], "tok");
    }
    for k in WORKERS {
        assert!(azctl::api::KNOWN_SECRETS.contains(&k), "{k} is reported by the setup status");
    }
}

#[test]
fn connecting_and_making_are_planned_and_their_tokens_never_are_words() {
    let connect = SetupCall::Connect { url: "libsql://db-acme.turso.io".to_string(), dry_run: true };
    let words = change_args(&connect);
    assert_eq!(words, ["setup", "connect", "--url", "libsql://db-acme.turso.io"]);
    let mut plan: Vec<&str> = words.iter().map(String::as_str).collect();
    plan.push("--dry-run");
    assert_eq!(SetupCall::of_args(&plan[1..]), Some(connect));
    let run = crate::actions::run_args_from_plan(&plan.iter().map(|w| (*w).to_string()).collect::<Vec<_>>());
    let run: Vec<&str> = run.iter().map(String::as_str).collect();
    assert_eq!(
        SetupCall::of_args(&run[1..]),
        Some(SetupCall::Connect { url: "libsql://db-acme.turso.io".to_string(), dry_run: false })
    );
    let mut forms = SetupForms::default();
    forms.set("control.token", "secret-token");
    forms.set("control.api-token", "platform-token");
    assert_eq!(vars_for(&forms, "setup connect")[0].1, "secret-token");
    assert_eq!(vars_for(&forms, "setup turso-create")[0].1, "platform-token");
    let make = SetupCall::TursoCreate {
        org: "acme".to_string(),
        database: "azlin-trial".to_string(),
        group: "default".to_string(),
        dry_run: true,
    };
    assert!(!make.args().iter().any(|w| w.contains("token")), "{:?}", make.args());
    assert_eq!(make.command(), "setup turso-create");
}
