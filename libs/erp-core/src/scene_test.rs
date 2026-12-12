use super::*;

use azul_appkit::app_state::{
    check_state_type, decode, decode_value, encode, encode_value, StateError, MAX_STATE_BYTES,
};
use serde_json::json;

fn company() -> CompanyScene {
    CompanyScene {
        name: "Mustermann GmbH".to_string(),
        language: "en".to_string(),
        today: "2026-10-03".to_string(),
        currency: "EUR".to_string(),
    }
}

/// A scene with something in each part.
fn full_scene() -> ErpScene {
    let mut scene = ErpScene::new(company());
    scene.session = Some(SessionScene { email: "admin@example.test".to_string(), role: "administrator".to_string() });
    let mut row = Map::new();
    row.insert("id".to_string(), json!("inv-1"));
    row.insert("total".to_string(), json!(119_000));
    scene.tables.insert("invoices".to_string(), vec![row]);
    scene.ui.route = "/sales/invoices/inv-1".to_string();
    scene.ui.selection = Some("inv-1".to_string());
    scene.ui.scroll = 12.5;
    scene.ui.filter = "Muster".to_string();
    scene
}

#[test]
fn an_empty_scene_is_written_in_the_envelope_of_the_design() {
    let value = encode_value(&ErpScene::new(company())).expect("written");
    assert_eq!(
        value,
        json!({
            "kind": "azerp",
            "version": 1,
            "state": {
                "company": { "name": "Mustermann GmbH", "language": "en", "today": "2026-10-03", "currency": "EUR" },
                "session": null,
                "tables": {},
                "ui": { "route": "/", "selection": null, "form": null, "dialog": null, "scroll": 0.0, "filter": "" }
            }
        })
    );
}

#[test]
fn an_empty_scene_comes_back_as_it_went() {
    let scene = ErpScene::new(company());
    let text = encode(&scene).expect("written");
    let back: ErpScene = decode(&text).expect("read back");
    assert_eq!(back, scene);
    assert_eq!(encode(&back).expect("written again"), text);
}

#[test]
fn a_scene_with_rows_and_a_session_comes_back_as_it_went() {
    let scene = full_scene();
    let back: ErpScene = decode(&encode(&scene).expect("written")).expect("read back");
    assert_eq!(back, scene);
}

#[test]
fn the_scene_type_passes_the_check_of_a_state_type() {
    check_state_type(&ErpScene::new(company())).expect("the empty scene is a good state type");
    check_state_type(&full_scene()).expect("the full scene is a good state type");
}

#[test]
fn a_scene_may_leave_out_everything_but_the_company() {
    let text = r#"{"kind":"azerp","version":1,"state":{"company":{"name":"A","language":"de","today":"2026-01-02","currency":"EUR"}}}"#;
    let scene: ErpScene = decode(text).expect("a short scene");
    assert_eq!(scene.session, None);
    assert!(scene.tables.is_empty());
    assert_eq!(scene.ui, UiScene::default());
    assert_eq!(scene.ui.route, "/");
}

#[test]
fn a_field_the_scene_does_not_know_is_refused_with_its_name() {
    for (path, field) in [("", "colour"), ("company", "tax_id"), ("ui", "zoom"), ("session", "password")] {
        let mut value = encode_value(&full_scene()).expect("written");
        let target = if path.is_empty() { &mut value["state"] } else { &mut value["state"][path] };
        target.as_object_mut().expect("an object").insert(field.to_string(), json!(1));
        let why = decode_value::<ErpScene>(value).err().expect("refused");
        assert!(matches!(&why, StateError::Scene(text) if text.contains(&format!("unknown field `{field}`"))), "{path}: {why}");
    }
}

#[test]
fn the_state_of_another_app_is_refused_by_its_kind() {
    let mut value = encode_value(&ErpScene::new(company())).expect("written");
    value["kind"] = json!("azdrive");
    let why = decode_value::<ErpScene>(value).err().expect("refused");
    assert_eq!(why, StateError::WrongKind { found: "azdrive".to_string(), expected: "azerp" });
    assert!(why.to_string().contains("\"azerp\""), "{why}");
}

#[test]
fn a_newer_version_is_refused_with_the_numbers_this_build_reads() {
    let mut value = encode_value(&ErpScene::new(company())).expect("written");
    value["version"] = json!(2);
    let why = decode_value::<ErpScene>(value).err().expect("refused");
    assert_eq!(why, StateError::TooNew { found: 2, oldest: 1, newest: 1 });
    assert!(why.to_string().contains("newer build"), "{why}");
}

#[test]
fn version_zero_is_refused_as_too_old() {
    let mut value = encode_value(&ErpScene::new(company())).expect("written");
    value["version"] = json!(0);
    let why = decode_value::<ErpScene>(value).err().expect("refused");
    assert_eq!(why, StateError::TooOld { found: 0, oldest: 1, newest: 1 });
}

#[test]
fn a_text_over_the_cap_is_refused_with_its_size_before_it_is_parsed() {
    assert_eq!(MAX_STATE_BYTES, 16 * 1024 * 1024);
    assert_eq!(limits::MAX_SCENE_BYTES, MAX_STATE_BYTES);
    let big = "x".repeat(MAX_STATE_BYTES + 1);
    let why = decode::<ErpScene>(&big).err().expect("refused");
    assert_eq!(why, StateError::TooLarge { bytes: MAX_STATE_BYTES + 1, cap: MAX_STATE_BYTES });
    let text = why.to_string();
    assert!(text.contains("16777217") && text.contains("16777216"), "{text}");
}

#[test]
fn a_scene_that_does_not_fit_is_refused_with_the_reason() {
    for (change, reason) in [
        (("company", "name", json!("  ")), "needs a name"),
        (("company", "language", json!("")), "needs a language"),
        (("company", "today", json!("2026-13-01")), "YYYY-MM-DD"),
        (("company", "today", json!("03.10.2026")), "YYYY-MM-DD"),
        (("company", "today", json!("2026-10-3")), "YYYY-MM-DD"),
        (("company", "currency", json!("eur")), "three capital letters"),
        (("company", "currency", json!("EURO")), "three capital letters"),
        (("session", "role", json!("")), "needs a role"),
        (("session", "email", json!("")), "email"),
    ] {
        let mut value = encode_value(&full_scene()).expect("written");
        let (part, field, to) = change;
        value["state"][part][field] = to;
        let why = decode_value::<ErpScene>(value).err().expect("refused");
        assert!(matches!(&why, StateError::Rebuild(text) if text.contains(reason)), "{part}.{field}: {why}");
    }
}

#[test]
fn a_company_name_over_the_cap_is_refused() {
    let mut scene = ErpScene::new(company());
    scene.company.name = "N".repeat(limits::MAX_NAME_CHARS + 1);
    let why = scene.check().err().expect("refused");
    assert!(why.contains("200"), "{why}");
    scene.company.name = "N".repeat(limits::MAX_NAME_CHARS);
    assert_eq!(scene.check(), Ok(()));
}

#[test]
fn a_scene_has_no_place_for_a_password_or_a_key() {
    let text = encode(&full_scene()).expect("written").to_lowercase();
    for word in ["password", "hash", "secret", "token", "private"] {
        assert!(!text.contains(word), "the scene text contains {word}");
    }
}

#[test]
fn the_kind_and_the_version_are_the_designs() {
    assert_eq!((SCENE_KIND, SCENE_VERSION), ("azerp", 1));
    assert_eq!(<ErpScene as azul_appkit::app_state::SceneState>::KIND, "azerp");
    assert_eq!(<ErpScene as azul_appkit::app_state::SceneState>::VERSION, 1);
}
