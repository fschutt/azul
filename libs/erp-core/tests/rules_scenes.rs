//! The scenes that carry the fixtures: the state files of the site screens
//! (`scripts/site_screens/states/erp-*.json`) and the `setup.app_state` of the e2e scenarios
//! (`examples/azul-erp/e2e/*.json`). Each must decode as an `ErpScene`, pass the checks of the
//! scene type, and hold rows of the fixtures only, with books that are right.
//!
//! The files are written by `scripts/azerp_scenarios.py`. The loader of a scene (the app's
//! `SceneState` hook) is lane L2's; this file needs only the scene type of `azul-erp-core`.
//!
//! lane L5: owns this file.

mod common;

use std::path::PathBuf;

use azul_appkit::app_state::{check_state_type, decode, decode_value, MAX_STATE_BYTES};
use azul_erp_core::scene::{ErpScene, TableMap};
use common::{fixture, invariants, rows, text, Row};
use serde_json::Value;

fn repo_file(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(relative)
}

fn is_the_row_of_a_fixture(table: &str, row: &Row, fixtures: &[TableMap]) -> bool {
    fixtures.iter().any(|f| rows(f, table).contains(row))
}

fn check_scene(what: &str, scene: &ErpScene, fixtures: &[TableMap]) {
    scene.check().unwrap_or_else(|e| panic!("{what}: the scene does not fit: {e}"));
    for (table, scene_rows) in &scene.tables {
        for row in scene_rows {
            assert!(is_the_row_of_a_fixture(table, row, fixtures), "{what}: a row of {table} is not a row of a fixture");
        }
    }
    check_state_type(scene).unwrap_or_else(|e| panic!("{what}: the scene type is not a good state type: {e}"));
}

#[test]
fn the_scenes_of_the_site_screens_decode_and_carry_fixture_rows() {
    let fixtures = [fixture("empty_company"), fixture("mustermann")];
    let folder = repo_file("scripts/site_screens/states");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&folder).expect("the folder of the scenes") {
        let path = entry.expect("a directory entry").path();
        let file = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
        if file.starts_with("erp-") && file.ends_with(".json") {
            let content = std::fs::read_to_string(&path).expect("a scene file");
            assert!(content.len() < MAX_STATE_BYTES, "{file} is over the cap of a scene");
            let scene: ErpScene = decode(&content).unwrap_or_else(|e| panic!("{file} is not a scene of AzERP: {e:?}"));
            check_scene(&file, &scene, &fixtures);
            found.push(file);
        }
    }
    found.sort();
    assert_eq!(found, ["erp-first-run.json", "erp-login.json", "erp-sidebar.json"], "the scene files of the AzERP screens");
}

#[test]
fn the_scenes_of_the_site_screens_show_the_gate_they_mean() {
    let folder = repo_file("scripts/site_screens/states");
    let load = |file: &str| -> ErpScene {
        let content = std::fs::read_to_string(folder.join(file)).expect("a scene file");
        decode(&content).unwrap_or_else(|e| panic!("{file}: {e:?}"))
    };
    // The gate comes from the scene: no session and no user is the set-up, no session and a user is the login, a session is the page.
    let first_run = load("erp-first-run.json");
    assert!(first_run.session.is_none() && rows(&first_run.tables, "users").is_empty());
    let login = load("erp-login.json");
    assert!(login.session.is_none() && !rows(&login.tables, "users").is_empty());
    let sidebar = load("erp-sidebar.json");
    let session = sidebar.session.as_ref().expect("the sidebar scene is signed in");
    assert_eq!(session.role, "administrator");
    assert!(rows(&sidebar.tables, "users").iter().any(|u| text(u, "email") == Some(session.email.as_str())), "the session's user is in the tables");
    assert_eq!(sidebar.ui.route, "/accounting/assets");
    assert_eq!(invariants(&sidebar.tables), Vec::<String>::new(), "the books of the sidebar scene are right");
}

#[test]
fn the_e2e_scenarios_carry_scenes_that_decode() {
    let fixtures = [fixture("empty_company"), fixture("mustermann")];
    let folder = repo_file("examples/azul-erp/e2e");
    let mut with_scene = 0;
    for entry in std::fs::read_dir(&folder).expect("the folder of the scenarios") {
        let path = entry.expect("a directory entry").path();
        let file = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
        if !file.ends_with(".json") {
            continue;
        }
        let content = std::fs::read_to_string(&path).expect("a scenario file");
        let parsed: Value = serde_json::from_str(&content).unwrap_or_else(|e| panic!("{file} is not JSON: {e}"));
        let tests = match parsed {
            Value::Array(items) => items,
            one => vec![one],
        };
        for test in tests {
            if let Some(state) = test.pointer("/setup/app_state") {
                let scene: ErpScene = decode_value(state.clone()).unwrap_or_else(|e| panic!("{file}: the app_state is no scene of AzERP: {e:?}"));
                check_scene(&file, &scene, &fixtures);
                with_scene += 1;
            }
        }
    }
    assert_eq!(with_scene, 14, "the AzERP scenarios with a scene: first run, login, sidebar, the way in, the lock and two role menus, each on desktop and phone");
}

#[test]
fn the_role_menu_scenes_hold_the_permission_rows_of_their_role_or_none() {
    // the accountant's menu comes from the rows of the fixture, the warehouse's from the seed rule of the app (no row at all)
    for (role, rows_held) in [("accountant", 63), ("warehouse", 0)] {
        for preset in ["desktop", "phone_host"] {
            let file = format!("erp_role_menu_{role}_{preset}.json");
            let content = std::fs::read_to_string(repo_file("examples/azul-erp/e2e").join(&file)).expect("a scenario file");
            let parsed: Value = serde_json::from_str(&content).expect("a scenario file is JSON");
            let state = parsed.pointer("/0/setup/app_state").unwrap_or_else(|| panic!("{file} has no scene"));
            let scene: ErpScene = decode_value(state.clone()).unwrap_or_else(|e| panic!("{file}: {e:?}"));
            assert_eq!(scene.session.as_ref().map(|s| s.role.as_str()), Some(role), "{file}: the role at the window");
            let held = rows(&scene.tables, "role_permissions");
            assert_eq!(held.len(), rows_held, "{file}: the permission rows of the scene");
            assert!(held.iter().all(|row| text(row, "role_id") == Some(role)), "{file}: a permission row of another role");
            assert!(scene.tables.contains_key("roles"), "{file}: the roles are in the scene");
        }
    }
}
