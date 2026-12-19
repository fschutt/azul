//! The login screen as it is drawn: the split on a desktop, the band on a phone, the buttons and the lines.

use std::path::PathBuf;

use azworkspace_core::{
    account::{create_now, Route},
    admin_model::Workspace,
    key_store::MemoryKeyStore,
    limits::Limits,
    words::Words,
};

use super::*;
use crate::{has_id, ws::Services};

fn app() -> RefAny {
    RefAny::new(())
}

/// A window on the login screen, as a real start shows it.
fn window(phone: bool) -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    ws.login = LoginUi { required: true, ..LoginUi::default() };
    ws.phone = phone;
    ws.login_art = decode_art();
    ws
}

#[test]
fn the_art_decodes_at_its_size() {
    assert!(decode_art().is_some(), "resources/login-art.png is a picture the engine reads");
}

#[test]
fn a_desktop_shows_the_form_beside_the_art_panel() {
    let _english = crate::l10n::in_english();
    let dom = screen(&window(false), &app());
    for id in [ID, "workspace-login-form", "workspace-login-panel", "workspace-login-art", "workspace-login-title", "workspace-login-create", "workspace-login-log-in", "workspace-login-where"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-login-band"));
    assert!(!has_id(&dom, "workspace-login-account"), "no account file: no account line");
}

#[test]
fn a_phone_shows_the_art_as_a_band_above_the_form() {
    let _english = crate::l10n::in_english();
    let dom = screen(&window(true), &app());
    assert!(has_id(&dom, "workspace-login-band"));
    assert!(has_id(&dom, "workspace-login-art"));
    assert!(!has_id(&dom, "workspace-login-panel"));
    assert!(has_id(&dom, "workspace-login-create"));
}

#[test]
fn without_the_picture_the_panel_is_the_blue_alone() {
    let _english = crate::l10n::in_english();
    let mut ws = window(false);
    ws.login_art = None;
    let dom = screen(&ws, &app());
    assert!(has_id(&dom, "workspace-login-panel"));
    assert!(!has_id(&dom, "workspace-login-art"));
}

#[test]
fn a_known_account_is_named_and_a_refusal_and_the_work_have_their_lines() {
    let _english = crate::l10n::in_english();
    let mut ws = window(false);
    let store = MemoryKeyStore::new();
    ws.login.file = Some(create_now(&store, 1_800_000_000).expect("an account").file);
    assert_eq!(ws.login.leads(), Doing::LogIn);
    assert!(has_id(&screen(&ws, &app()), "workspace-login-account"));
    ws.login.step = Step::Refused(Words::new("azworkspace-login-other-key"));
    assert!(has_id(&screen(&ws, &app()), "workspace-login-problem"));
    ws.login.step = Step::Working(Doing::LogIn);
    let dom = screen(&ws, &app());
    assert!(has_id(&dom, "workspace-login-working"));
    assert!(!has_id(&dom, "workspace-login-problem"));
}

#[test]
fn the_route_names_the_place_of_the_key() {
    let _english = crate::l10n::in_english();
    for (place, words) in [
        (KeyPlace::Keychain, "The key stays in this Mac's keychain."),
        (KeyPlace::Keyring, "The key stays in this computer's keyring."),
        (KeyPlace::Keystore, "The key stays in this phone's keystore."),
        (KeyPlace::Passkey, "Your browser asks for your passkey."),
    ] {
        assert_eq!(azul_appkit::l10n::t(ws_login::where_words(place)), words);
    }
}

fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(text) = dom.root.node_type.get_text().into_option() {
        out.push(text.as_str().to_string());
    }
    for child in dom.children.as_slice() {
        texts(child, out);
    }
}

#[test]
fn a_phone_window_names_the_phone_keystore_whatever_the_device_said_at_the_start() {
    let _english = crate::l10n::in_english();
    // the route of the start says a computer; the window is a phone
    let mut ws = window(true);
    ws.login.route = Route::Keyring;
    let mut said = Vec::new();
    texts(&screen(&ws, &app()), &mut said);
    assert!(said.iter().any(|t| t == "The key stays in this phone's keystore."), "{said:?}");
    assert!(!said.iter().any(|t| t.contains("computer") || t.contains("keychain")), "{said:?}");
}
