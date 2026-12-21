use azworkspace_core::{databases::MAIN, networks_sample::sample_with_networks};

use super::*;
use crate::{has_id, screen::Stage};

const SITE: &str = "www.example.org";

fn app() -> RefAny {
    RefAny::new(())
}

/// The sample with the database `Blog`; `missed` are the servers that did not take it.
fn world(missed: &[&str]) -> (Workspace, Stage) {
    let mut model = sample_with_networks();
    let owner = model.people.first().map(|p| p.address()).unwrap_or_default();
    let stage = Stage::new(&owner);
    let binding = SiteBinding { host: SITE.to_string(), alias: MAIN.to_string(), access: DbAccess::ReadWrite, on: Vec::new(), missed: missed.iter().map(ToString::to_string).collect() };
    model.databases.list.push(Database { id: "db-0".to_string(), name: "Blog".to_string(), engine: Engine::MySql, address: "mysql://blog@db.example.net/blog".to_string(), secret_name: None, tls: DbTls::Plain, bindings: vec![binding] });
    (model, stage)
}

#[test]
fn the_page_shows_each_website_and_the_way_to_try_a_missed_server_again() {
    let _words = crate::l10n::in_english();
    let (model, stage) = world(&["vps2"]);
    let dom = page(&DatabasesUi::default(), &model, &stage.facts(), &app());
    for id in ["workspace-database-row-0", "workspace-database-change-0", "workspace-database-bind-0", "workspace-database-remove-0", "workspace-database-binding-0-0", "workspace-database-missed-0-0", "workspace-database-again-0-0", "workspace-database-check-0-0", "workspace-database-unbind-0-0"] {
        assert!(has_id(&dom, id), "{id}");
    }
    let (model, stage) = world(&[]);
    let dom = page(&DatabasesUi::default(), &model, &stage.facts(), &app());
    assert!(!has_id(&dom, "workspace-database-missed-0-0") && !has_id(&dom, "workspace-database-again-0-0"));
}

#[test]
fn the_form_asks_for_what_the_engine_and_the_encryption_need() {
    let _words = crate::l10n::in_english();
    let (model, stage) = world(&[]);
    let mut st = DatabasesUi::default();
    let show = |st: &DatabasesUi, which: &DatabaseSheet| sheet(st, &model, &stage.facts(), &app(), which).1;
    let dom = show(&st, &DatabaseSheet::Add);
    for id in ["workspace-database-name", "workspace-database-address", "workspace-database-database", "workspace-database-user", "workspace-database-password", "workspace-database-site-0", "workspace-database-save"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-database-ca") && !has_id(&dom, "workspace-database-tls-warning") && !has_id(&dom, "workspace-database-access-ro"));
    st.engine = Engine::LibSql;
    st.tls = TlsPick::Ca;
    st.site = Some("docs.example.org".to_string());
    let dom = show(&st, &DatabaseSheet::Add);
    assert!(!has_id(&dom, "workspace-database-user") && has_id(&dom, "workspace-database-ca") && has_id(&dom, "workspace-database-ca-browse") && has_id(&dom, "workspace-database-access-ro"));
    st.tls = TlsPick::Plain;
    assert!(has_id(&show(&st, &DatabaseSheet::Add), "workspace-database-tls-warning"));
    let remove = show(&st, &DatabaseSheet::Remove { id: "db-0".to_string() });
    assert!(has_id(&remove, "workspace-database-remove-sites") && has_id(&remove, "workspace-database-remove-go"));
}

/// Row 14 of the review: green stands for a chain that was checked and holds, never for nothing.
#[test]
fn the_light_of_a_log_is_green_only_for_a_chain_that_holds() {
    let _words = crate::l10n::in_english();
    let summary = |intact: Option<u64>, broken: Option<u64>| Ok(AuditSummary { chain_intact_up_to: intact, broken_at: broken, entries: Vec::new() });
    let verify = |ok: bool, broken: Option<u64>| Ok(AuditVerify { ok, chain_intact_up_to: Some(40), broken_at: broken, checked: 40, message: None });
    assert_eq!(chain(&summary(None, None), None).0, None);
    assert_eq!(chain(&summary(Some(3), None), None).0, Some(Level::Ok));
    assert_eq!(chain(&summary(Some(3), Some(4)), None).0, Some(Level::Fail));
    assert_eq!(chain(&summary(Some(3), None), Some(&verify(false, Some(2)))).0, Some(Level::Fail));
    assert_eq!(chain(&summary(Some(3), None), Some(&verify(false, None))).0, Some(Level::Fail));
    assert_eq!(chain(&summary(Some(3), None), Some(&verify(true, None))).0, Some(Level::Ok));
    assert_eq!(chain(&Err(Words::new("azworkspace-databases-backend-unreachable")), None).0, Some(Level::Fail));
}
