//! The scene of the window: what a scene makes of the state and what the state writes back. The
//! database is the test's in-memory one (`fake_db_test`) with a loader that inserts the scene's rows;
//! the real `MemDb` and `load_tables` are L1's.

use std::sync::Arc;

use azul_erp_core::{ErpDb, ErpScene, TableMap, Val};
use serde_json::{json, Value};

use super::{build, scrub};
use crate::{access::Gate, fake_db_test::FakeDb, ui::jobs::ListStatus, ui::Erp};

/// A JSON value as the database's.
fn val_of(value: &Value) -> Val {
    match value {
        Value::Null => Val::Null,
        Value::Bool(b) => Val::Int(i64::from(*b)),
        Value::Number(n) => n.as_i64().map_or_else(|| Val::Real(n.as_f64().unwrap_or(0.0)), Val::Int),
        Value::String(t) => Val::Text(t.clone()),
        other => panic!("a scene value that is no value of the database: {other}"),
    }
}

/// The loader of these tests: one `__insert` per row.
fn load(db: &dyn ErpDb, tables: &TableMap) -> Result<(), String> {
    for (table, rows) in tables {
        for row in rows {
            let args: Vec<(&str, Val)> = row.iter().map(|(name, value)| (name.as_str(), val_of(value))).collect();
            db.run(&format!("{table}__insert"), &args).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn user(id: &str, email: &str, name: &str, role: &str) -> Value {
    json!({ "id": id, "email": email, "full_name": name, "password_hash": "", "role_id": role })
}

/// The scene text of a company with `users`, who is signed in, and the page.
fn scene(session: Option<(&str, &str)>, route: &str, users: &[Value]) -> ErpScene {
    let session = session.map(|(email, role)| json!({ "email": email, "role": role }));
    serde_json::from_value(json!({
        "company": { "name": "Mustermann GmbH", "language": "en", "today": "2026-10-03", "currency": "EUR" },
        "session": session,
        "tables": { "users": users },
        "ui": { "route": route, "filter": "inv" }
    }))
    .expect("the scene fits the types")
}

fn made(scene: ErpScene) -> Result<(Erp, Arc<FakeDb>), String> {
    let db = Arc::new(FakeDb::new());
    let erp = build(scene, Arc::clone(&db) as Arc<dyn ErpDb>, load)?;
    Ok((erp, db))
}

/// The path of the first table page of the database whose rows come from `table`.
fn page_of_table(erp: &Erp, table: &str) -> String {
    let catalog = &erp.state.catalog;
    catalog
        .pages
        .iter()
        .find(|p| {
            p.view
                .as_deref()
                .and_then(|id| erp.state.views.view(id))
                .is_some_and(|v| crate::views::generic::table_of(catalog, v).as_deref() == Some(table) && v.kind_of_records().is_none())
        })
        .map(|p| p.path.clone())
        .unwrap_or_else(|| panic!("no page of the database lists {table}"))
}

#[test]
fn a_scene_with_a_session_signs_in_without_a_password_and_holds_the_roles_permissions() {
    let _words = crate::l10n::in_english();
    let users = [user("usr-1", "anna@example.test", "Anna Verkauf", "sales")];
    let (erp, _) = made(scene(Some(("Anna@Example.test", "sales")), "/assets/categories", &users)).expect("the scene makes a window");
    assert_eq!(erp.access.gate, Gate::Open);
    assert_eq!(erp.access.email, "anna@example.test");
    assert_eq!(erp.access.name, "Anna Verkauf");
    assert_eq!(erp.access.company, "Mustermann GmbH");
    let all = erp.state.catalog.all_permissions();
    assert_eq!(erp.access.permissions(), &crate::auth::seed_permissions("sales", &all));
    assert_eq!(erp.access.session.as_ref().map(|s| s.role_id.as_str()), Some("sales"));
    assert_eq!(erp.state.page, "/assets/categories");
    assert_eq!(erp.state.today.to_string(), "2026-10-03");
    assert_eq!(erp.filter, "inv");
    assert!(erp.state.loaded, "a scene's register is empty and nothing is being read");
}

#[test]
fn a_user_the_tables_do_not_list_still_gets_a_session_with_the_email_as_its_name() {
    let _words = crate::l10n::in_english();
    let (erp, _) = made(scene(Some(("admin@example.test", "administrator")), "/", &[])).expect("the scene makes a window");
    assert_eq!(erp.access.gate, Gate::Open);
    assert_eq!(erp.access.name, "admin@example.test");
    let all = erp.state.catalog.all_permissions();
    assert_eq!(erp.access.permissions(), &all, "the administrator holds every key");
}

#[test]
fn no_session_and_no_user_is_the_first_run_set_up_with_empty_fields() {
    let _words = crate::l10n::in_english();
    let (erp, _) = made(scene(None, "/", &[])).expect("the scene makes a window");
    assert_eq!(erp.access.gate, Gate::SetUp);
    assert!(erp.access.session.is_none());
    assert!(erp.access.setup.company.is_empty() && erp.access.setup.email.is_empty() && erp.access.setup.name.is_empty());
    assert!(erp.access.setup.password.is_empty() && erp.access.setup.again.is_empty());
    assert!(erp.counts.is_empty(), "nothing is counted before somebody is signed in");
}

#[test]
fn no_session_with_users_is_the_login() {
    let _words = crate::l10n::in_english();
    let users = [user("usr-1", "anna@example.test", "Anna Verkauf", "sales")];
    let (erp, _) = made(scene(None, "/", &users)).expect("the scene makes a window");
    assert_eq!(erp.access.gate, Gate::Login);
    assert!(erp.access.session.is_none());
    assert!(erp.access.login.email.is_empty() && erp.access.login.password.is_empty());
}

#[test]
fn the_counts_of_the_sidebar_and_the_page_are_read_at_once() {
    let _words = crate::l10n::in_english();
    let users = [
        user("usr-1", "anna@example.test", "Anna Verkauf", "administrator"),
        user("usr-2", "bernd@example.test", "Bernd Einkauf", "purchasing"),
    ];
    let probe = made(scene(Some(("anna@example.test", "administrator")), "/", &users)).expect("a window").0;
    let route = page_of_table(&probe, "users");
    let (erp, _) = made(scene(Some(("anna@example.test", "administrator")), &route, &users)).expect("the scene makes a window");
    assert_eq!(erp.counts.get("users"), Some(&2));
    assert_eq!(erp.generic.page, route);
    assert!(!matches!(erp.generic.status, ListStatus::Idle | ListStatus::Loading), "the page was read, well or badly");
}

#[test]
fn a_scene_that_does_not_fit_is_refused_with_the_reason() {
    let _words = crate::l10n::in_english();
    let refused = |scene: ErpScene| made(scene).err().expect("the scene is refused");
    let mut bad_day = scene(None, "/", &[]);
    bad_day.company.today = "yesterday".to_string();
    assert!(refused(bad_day).contains("today"));
    let mut no_name = scene(None, "/", &[]);
    no_name.company.name = "  ".to_string();
    assert!(refused(no_name).contains("name"));
    let nowhere = refused(scene(None, "/nowhere/at/all", &[]));
    assert!(nowhere.contains("/nowhere/at/all"), "{nowhere}");
    let mut odd_table = scene(None, "/", &[]);
    odd_table.tables.insert("no_such_table".to_string(), vec![serde_json::Map::new()]);
    assert!(refused(odd_table).contains("no_such_table"));
}

#[test]
fn the_state_writes_who_is_signed_in_and_the_page_and_nothing_secret() {
    use azul_appkit::app_state::SceneState;
    let _words = crate::l10n::in_english();
    let users = [user("usr-1", "anna@example.test", "Anna Verkauf", "sales")];
    let (mut erp, _) = made(scene(Some(("anna@example.test", "sales")), "/assets/locations", &users)).expect("a window");
    erp.filter = "loc".to_string();
    let written = erp.to_scene();
    assert_eq!(written.company.name, "Mustermann GmbH");
    assert_eq!(written.company.today, "2026-10-03");
    assert_eq!(written.company.language, "en");
    assert_eq!(written.company.currency, "EUR");
    let session = written.session.as_ref().expect("somebody is signed in");
    assert_eq!((session.email.as_str(), session.role.as_str()), ("anna@example.test", "sales"));
    assert_eq!(written.ui.route, "/assets/locations");
    assert_eq!(written.ui.filter, "loc");
    assert!(written.check().is_ok(), "what the state writes, the scene's own check accepts");
    let text = serde_json::to_string(&written).expect("the scene is JSON");
    assert!(!text.contains("azp1."), "no password record in a scene");
    assert!(!text.to_lowercase().contains("\"password\""), "no password in a scene");
}

#[test]
fn the_window_before_the_set_up_writes_a_scene_the_loader_accepts() {
    use azul_appkit::app_state::SceneState;
    let _words = crate::l10n::in_english();
    let erp = Erp::new(azul::prelude::RefAny::new(()), crate::app::State::new(crate::fixtures_test::today()), false, (1280.0, 800.0));
    let written = erp.to_scene();
    assert!(written.session.is_none());
    assert!(written.check().is_ok(), "an empty company name is written as the app's name: {:?}", written.company);
}

#[test]
fn the_password_record_is_emptied_in_the_users_rows() {
    let mut tables = TableMap::new();
    let row = |hash: &str| match json!({ "id": "usr-1", "password_hash": hash }) {
        Value::Object(map) => map,
        _ => unreachable!(),
    };
    tables.insert("users".to_string(), vec![row("azp1.3.65536.3.4.aa.bb"), row("")]);
    tables.insert("roles".to_string(), vec![row("keep")]);
    scrub(&mut tables);
    assert!(tables["users"].iter().all(|r| r["password_hash"] == json!("")));
    assert_eq!(tables["roles"][0]["password_hash"], json!("keep"), "only the users' rows");
    assert_eq!(tables["users"][0]["id"], json!("usr-1"));
}
