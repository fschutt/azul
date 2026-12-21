use super::*;
use crate::{
    databases::{DbAccess, DbTls, Engine, PASSWORD_SECRET},
    words::Words,
};

const HOST: &str = "wp.example.org";

fn plan() -> BindPlan {
    BindPlan {
        site: SiteOn { host: HOST.to_string(), to: vec![Serve::Network("mesh".to_string())] },
        engine: Engine::MySql,
        address: "mysql://wp@db.example.net:3306/wp".to_string(),
        tls: DbTls::System,
        access: DbAccess::ReadWrite,
        secret_name: PASSWORD_SECRET.to_string(),
    }
}

fn two() -> FakeDatabases {
    FakeDatabases::new(1_800_000_000).with_network("mesh", &["vps1", "vps2"])
}

#[test]
fn every_server_of_the_website_gets_the_database_and_a_silent_one_is_named() {
    let fake = two().with_password("right");
    fake.set_silent("vps2", true);
    let plan = plan();
    let done = fake.set_secret(&plan.site, PASSWORD_SECRET, &Secret::new("wrong")).expect("sent");
    assert_eq!(done, [("vps1".to_string(), Ok(())), ("vps2".to_string(), Err(DatabasesError::Unreachable))]);
    fake.bind(&plan).expect("sent");
    assert!(fake.bound("vps1", HOST).is_some() && fake.bound("vps2", HOST).is_none());
    let health = fake.check(&plan.site).expect("sent");
    assert!(matches!(&health[0].1, Ok(health) if !health.ok && health.message.is_some()));
    fake.set_silent("vps2", false);
    fake.set_secret(&plan.site, PASSWORD_SECRET, &Secret::new("right")).expect("sent");
    fake.bind(&plan).expect("sent");
    assert!(fake.check(&plan.site).expect("sent").iter().all(|(_, health)| health.as_ref().is_ok_and(|health| health.ok)));
    assert!(fake.calls().iter().all(|line| !line.contains("right") && !line.contains("wrong")), "{:?}", fake.calls());
}

#[test]
fn a_password_in_the_address_and_an_engine_the_relay_does_not_speak_are_refused() {
    let fake = two();
    let leaky = BindPlan { address: "mysql://wp:hunter2@db.example.net/wp".to_string(), ..plan() };
    assert_eq!(fake.bind(&leaky), Err(DatabasesError::Refused(Words::new("azworkspace-databases-address-secret"))));
    let postgres = BindPlan { engine: Engine::Postgres, address: "postgres://wp@db.example.net/wp".to_string(), ..plan() };
    assert!(fake.bind(&postgres).is_err() && fake.calls().is_empty());
}

#[test]
fn a_website_that_loses_its_database_leaves_no_password_behind() {
    let fake = two();
    let plan = plan();
    fake.set_secret(&plan.site, PASSWORD_SECRET, &Secret::new("right")).expect("sent");
    fake.bind(&plan).expect("sent");
    assert!(fake.has_secret("vps1", HOST) && fake.has_secret("vps2", HOST));
    fake.unbind(&plan.site).expect("sent");
    assert!(!fake.has_secret("vps1", HOST) && !fake.has_secret("vps2", HOST) && fake.bound("vps1", HOST).is_none());
}

#[test]
fn a_statement_is_switched_on_every_server_and_the_log_of_each_holds() {
    let fake = two();
    let plan = plan();
    fake.bind(&plan).expect("sent");
    fake.set_statement(&plan.site, "stmt-1", false).expect("sent");
    for (server, rows) in fake.statements(&plan.site).expect("sent") {
        assert_eq!(rows.expect("answered")[0].state, StatementState::Disabled, "{server}");
    }
    assert!(fake.set_statement(&plan.site, "stmt-9", false).expect("sent")[0].1.is_err());
    let read = fake.audit_read(&plan.site, 1).expect("sent");
    assert!(read.iter().all(|(_, summary)| summary.as_ref().is_ok_and(|s| s.entries.len() == 1 && s.chain_intact_up_to == Some(2) && s.broken_at.is_none())));
    fake.tamper_audit("vps2", HOST, 1);
    let verify = fake.audit_verify(&plan.site).expect("sent");
    assert!(verify[0].1.as_ref().is_ok_and(|v| v.ok) && verify[1].1.as_ref().is_ok_and(|v| !v.ok && v.broken_at == Some(1)));
}

#[test]
fn the_log_of_one_server_is_exported_whole_or_not_at_all() {
    let fake = two();
    let plan = plan();
    fake.set_secret(&plan.site, PASSWORD_SECRET, &Secret::new("not-in-the-log")).expect("sent");
    fake.bind(&plan).expect("sent");
    let json = fake.audit_export("vps1", HOST, AuditFormat::Json).expect("json");
    assert_eq!(serde_json::from_str::<Vec<AuditEntry>>(&json).expect("entries").len(), 2);
    let csv = fake.audit_export("vps1", HOST, AuditFormat::Csv).expect("csv");
    assert!(csv.starts_with("seq,at,action,") && csv.lines().count() == 3 && !csv.contains("not-in-the-log"));
    fake.set_silent("vps1", true);
    assert_eq!(fake.audit_export("vps1", HOST, AuditFormat::Csv), Err(DatabasesError::Unreachable));
}

#[test]
fn every_error_has_words_and_what_a_server_said_is_shown_short() {
    assert_eq!(DatabasesError::Unreachable.words().key, "azworkspace-databases-backend-unreachable");
    assert_eq!(DatabasesError::TooOld.words().key, "azworkspace-databases-backend-old");
    let said = DatabasesError::Failed("x".repeat(5000)).words();
    assert_eq!((said.key.as_str(), said.get("why").map(str::len)), ("azworkspace-databases-backend-failed", Some(300)));
    assert_eq!(DatabasesError::Refused(Words::new("custom")).words().key, "custom");
}
