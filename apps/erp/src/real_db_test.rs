//! The app against the real registry and the in-memory database of `azlin-erp-core` (`MemDb`): every
//! statement the sign-in and the lists send is one the registry has and accepts, the first run and
//! the lock work on the real tables, and a scene written by the window reads back as it was.

use std::sync::Arc;

use azul_appkit::app_state::{check_state_type, SceneState};
use azul_crypto::rng::testing::SeqRng;
use azul_erp_core::{ErpDb, ErpScene, ListQuery, MemDb, Val};
use chrono::{NaiveDate, NaiveDateTime};

use crate::{
    auth::{self, login, set_up, LoginInput, LoginProblem, Passwords, SetUpInput},
    ui::{jobs, Erp},
    views::{
        generic::{self, PAGE_ROWS},
        ViewKind,
    },
};

/// The engine is parsed on 64 MiB of stack in a debug build (a thread of a test has 2 MiB): the body
/// of each test runs on a thread of that size, and what the test says in words is said on it.
macro_rules! big_test {
    ($(fn $name:ident() $body:block)*) => {
        $(
            #[test]
            fn $name() {
                crate::ui::jobs::on_engine_stack(|| {
                    let _words = crate::l10n::in_english();
                    $body
                })
                .expect("the test ran");
            }
        )*
    };
}

const PASSWORD: &str = "correct horse battery staple";

fn memdb() -> Arc<MemDb> {
    Arc::new(MemDb::new(crate::erp_data::registry().expect("the packed registry")).expect("the database"))
}

fn now() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, 12).and_then(|d| d.and_hms_opt(9, 30, 0)).expect("a date")
}

fn input() -> SetUpInput {
    SetUpInput {
        company: "Mustermann GmbH".into(),
        language: "de".into(),
        name: "Erika Musterfrau".into(),
        email: "erika.musterfrau@example.test".into(),
        password: PASSWORD.into(),
        again: PASSWORD.into(),
    }
}

fn keys() -> std::collections::BTreeSet<String> {
    crate::catalog::Catalog::embedded().0.all_permissions()
}

big_test! {
    fn the_first_run_and_the_sign_in_work_on_the_real_tables() {
        let db = memdb();
        let pw = Passwords::light();
        assert_eq!(auth::needs_setup(db.as_ref()), Ok(true));
        let mut log = Vec::new();
        let opened =
            set_up(db.as_ref(), &input(), &pw, &keys(), &mut SeqRng::counting(7, 4096), now(), &mut log).expect("the set-up");
        assert_eq!(opened.session.role_id, "administrator");
        assert_eq!(auth::needs_setup(db.as_ref()), Ok(false));
        assert_eq!(auth::setting(db.as_ref(), "company_name"), Ok(Some("Mustermann GmbH".to_string())));
        assert_eq!(auth::setting(db.as_ref(), "language"), Ok(Some("de".to_string())));
        let roles = db.run("roles__count", &[]).expect("the roles");
        assert_eq!(roles.rows[0][0], Val::Int(6));
        let users = db.run("users__count", &[]).expect("the users");
        assert_eq!(users.rows[0][0], Val::Int(1));

        let mut random = SeqRng::counting(100, 1 << 16);
        let mut try_login = |password: &str, at: NaiveDateTime| {
            let who = LoginInput { email: "Erika.Musterfrau@example.test".into(), password: password.into() };
            let mut log = Vec::new();
            let answer = login(db.as_ref(), &who, &pw, &keys(), &mut random, at, &mut log);
            assert!(answer.is_ok() || !log.iter().any(|l| l.starts_with("AZERP_LOGIN_FAILED")), "{answer:?} {log:?}");
            answer
        };
        let first = try_login(PASSWORD, now()).expect("the right password signs in");
        assert!(!first.session.permissions.is_empty(), "a signed-in administrator holds permissions");
        for _ in 0..3 {
            assert_eq!(try_login("wrong wrong wrong", now()), Err(LoginProblem::Wrong));
        }
        assert_eq!(try_login("wrong wrong wrong", now()), Err(LoginProblem::Locked(30)));
        assert_eq!(try_login(PASSWORD, now()), Err(LoginProblem::Locked(30)), "locked, the right password too");
        assert!(try_login(PASSWORD, now() + chrono::Duration::seconds(31)).is_ok());
        let audit = db.run("audit_logs__count", &[]).expect("the audit log");
        assert!(matches!(audit.rows[0][0], Val::Int(n) if n >= 5), "{audit:?}");
    }

    fn every_list_page_sends_a_statement_the_registry_has_with_arguments_it_accepts() {
        let db = memdb();
        let (catalog, views) = crate::catalog::Catalog::embedded();
        let mut listed = 0;
        let mut refused = Vec::new();
        for page in &catalog.pages {
            let Some(view) = page.view.as_deref().and_then(|id| views.view(id)) else {
                continue;
            };
            if view.kind != ViewKind::Table || view.kind_of_records().is_some() {
                continue;
            }
            let Some(source) = generic::source(&catalog, view) else {
                refused.push(format!("{} has no source", view.id));
                continue;
            };
            let query = ListQuery { filters: Vec::new(), sort: None, limit: PAGE_ROWS, offset: 0 };
            match generic::list(db.as_ref(), &source, &query) {
                Ok(rows) if rows.is_empty() => listed += 1,
                Ok(rows) => refused.push(format!("{}: a new database has {} rows", view.id, rows.len())),
                Err(e) => refused.push(format!("{}: {} is refused: {e}", view.id, source.statement)),
            }
        }
        assert!(refused.is_empty(), "{} of {} list pages are refused: {refused:#?}", refused.len(), refused.len() + listed);
        assert!(listed >= 50, "{listed} list pages");
    }

    fn every_counted_table_has_its_count_statement() {
        let db = memdb();
        let erp = crate::fixtures_test::erp();
        let tables = jobs::count_tables(&erp);
        assert!(tables.len() > 20);
        for table in tables {
            assert_eq!(generic::count(db.as_ref(), &table), Ok(0), "{table}");
        }
    }
}

fn a_scene() -> ErpScene {
    serde_json::from_value(serde_json::json!({
        "company": { "name": "Mustermann GmbH", "language": "en", "today": "2026-10-03", "currency": "EUR" },
        "session": { "email": "erika.musterfrau@example.test", "role": "administrator" },
        "tables": {
            "roles": [{ "id": "administrator", "name": "Administrator" }],
            "users": [{
                "id": "usr-1", "email": "erika.musterfrau@example.test", "full_name": "Erika Musterfrau",
                "password_hash": "", "role_id": "administrator"
            }]
        },
        "ui": { "route": "/accounting/assets", "filter": "" }
    }))
    .expect("the scene fits the types")
}

big_test! {
    fn the_window_makes_a_state_of_a_scene_and_writes_it_back_the_same() {
        let erp = Erp::from_scene(a_scene(), 1).expect("the scene makes a window");
        assert_eq!(erp.access.email, "erika.musterfrau@example.test");
        assert_eq!(erp.access.name, "Erika Musterfrau");
        assert_eq!(erp.counts.get("users"), Some(&1));
        check_state_type(&erp).expect("the state type keeps the rules of the scene");
        let written = erp.to_scene();
        let users = written.tables.get("users").expect("the users are in the scene");
        assert_eq!(users.len(), 1);
        assert_eq!(users[0]["password_hash"], serde_json::json!(""), "a scene carries no hash");
    }

    fn a_scene_without_a_session_and_without_users_is_the_set_up_and_signing_in_works_on_it() {
        let mut scene = a_scene();
        scene.session = None;
        scene.tables.clear();
        let erp = Erp::from_scene(scene, 1).expect("the scene makes a window");
        assert_eq!(erp.access.gate, crate::access::Gate::SetUp);
        let db = erp.db.clone().expect("the window has its database");
        let opened = set_up(db.as_ref(), &input(), &Passwords::light(), &keys(), &mut SeqRng::counting(7, 4096), now(), &mut Vec::new())
            .expect("the set-up on the scene's database");
        assert_eq!(opened.email, "erika.musterfrau@example.test");
        assert_eq!(auth::needs_setup(db.as_ref()), Ok(false));
    }
}

/// The text of a scene file of the site or of an e2e scenario (`scripts/site_screens/states`).
fn site_scene(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/site_screens/states").join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

big_test! {
    fn the_scenes_of_the_scenarios_make_the_window_they_name() {
        let first = azul_appkit::app_state::decode::<Erp>(&site_scene("erp-first-run.json")).expect("the first-run scene");
        assert_eq!(first.access.gate, crate::access::Gate::SetUp, "no user: the set-up");
        let login = azul_appkit::app_state::decode::<Erp>(&site_scene("erp-login.json")).expect("the login scene");
        assert_eq!(login.access.gate, crate::access::Gate::Login, "users and no session: the sign-in");
        assert_eq!(login.access.company, "Mustermann GmbH");
        let register = azul_appkit::app_state::decode::<Erp>(&site_scene("erp-sidebar.json")).expect("the sidebar scene");
        assert_eq!(register.access.gate, crate::access::Gate::Open);
        assert_eq!(register.access.email, "erika.musterfrau@example.test");
        assert_eq!(register.state.route().map(|r| r.view.id.clone()).as_deref(), Some("assets_fixed_asset_list"));
        assert_eq!(crate::ui::sidebar::modules(&register).len(), 16, "the administrator sees the 16 groups");
        assert!(register.counts.values().any(|n| *n > 0), "the sidebar counts rows of the scene: {:?}", register.counts);
    }
}
