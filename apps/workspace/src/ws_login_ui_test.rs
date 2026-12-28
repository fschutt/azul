//! The login screen as it is drawn: the form beside the picture on a desktop and under it on a phone, the two buttons.

use std::path::PathBuf;

use azworkspace_core::{account::create_now, admin_model::Workspace, key_store::MemoryKeyStore, limits::Limits};

use super::*;
use crate::{has_id, ws::Services, ws_login::LoginUi};

/// The month of the tests: April, the couple with the rings.
const MONTH: u32 = 4;

fn app() -> RefAny {
    RefAny::new(())
}

/// A window on the login screen, as a real start shows it.
fn window(phone: bool) -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    ws.login = LoginUi { required: true, month: MONTH, ..LoginUi::default() };
    ws.phone = phone;
    ws.login_art = ws_login_art::decode(ws_login_art::of(MONTH));
    ws
}

/// The ids of `dom` in the order of the page.
fn ids_in_order(dom: &Dom, wanted: &[&str], out: &mut Vec<String>) {
    for id in wanted {
        if dom.root.has_id(AzString::from(*id)) {
            out.push((*id).to_string());
        }
    }
    for child in dom.children.as_slice() {
        ids_in_order(child, wanted, out);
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
fn a_desktop_shows_the_name_and_the_form_on_the_left_and_the_picture_on_the_right() {
    let _english = crate::l10n::in_english();
    let dom = screen(&window(false), &app());
    for id in [ID, "workspace-login-panel", "workspace-login-name", "workspace-login-art", "workspace-login-form", "workspace-login-create", "workspace-login-log-in"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-login-band"));
    assert!(!has_id(&dom, "workspace-login-account"), "no account file: no account label");
    let mut order = Vec::new();
    ids_in_order(&dom, &["workspace-login-panel", "workspace-login-form"], &mut order);
    assert_eq!(order, ["workspace-login-form", "workspace-login-panel"], "the form comes first: it is the left side");
}

#[test]
fn a_phone_shows_the_picture_at_the_top_and_the_form_at_the_bottom() {
    let _english = crate::l10n::in_english();
    let dom = screen(&window(true), &app());
    for id in ["workspace-login-band", "workspace-login-name", "workspace-login-art", "workspace-login-form", "workspace-login-create", "workspace-login-log-in"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-login-panel"));
    let mut order = Vec::new();
    ids_in_order(&dom, &["workspace-login-band", "workspace-login-form"], &mut order);
    assert_eq!(order, ["workspace-login-band", "workspace-login-form"], "the picture comes first: it is the top");
}

#[test]
fn the_screen_says_the_name_and_its_buttons_and_nothing_else() {
    let _english = crate::l10n::in_english();
    for phone in [false, true] {
        let mut said = Vec::new();
        texts(&screen(&window(phone), &app()), &mut said);
        let may_say = ["Welcome to", "AZLIN", "Workspace", "Create new account", "Log in", "Restore workspace"];
        for text in &said {
            assert!(text.trim().is_empty() || may_say.contains(&text.as_str()), "phone: {phone}: {text:?} is said");
        }
        for text in ["Welcome to", "AZLIN", "Workspace"] {
            assert!(said.iter().any(|have| have == text), "phone: {phone}: {text}: {said:?}");
        }
    }
}

#[test]
fn the_month_picks_the_picture_and_its_spoken_name() {
    let _english = crate::l10n::in_english();
    assert_eq!(spoken(ws_login_art::of(4)), "April: a painting from the Très Riches Heures");
    assert_eq!(spoken(ws_login_art::of(11)), "November: a painting from the Très Riches Heures");
}

#[test]
fn without_the_picture_the_form_has_the_window_alone() {
    let _english = crate::l10n::in_english();
    let mut ws = window(false);
    ws.login_art = None;
    let dom = screen(&ws, &app());
    assert!(has_id(&dom, "workspace-login-name") && has_id(&dom, "workspace-login-form"));
    assert!(!has_id(&dom, "workspace-login-art") && !has_id(&dom, "workspace-login-panel"));
}

#[test]
fn a_known_account_is_named_beside_log_in_and_a_refusal_has_its_reason() {
    let _english = crate::l10n::in_english();
    for phone in [false, true] {
        let mut ws = window(phone);
        let store = MemoryKeyStore::new();
        ws.login.file = Some(create_now(&store, 1_800_000_000).expect("an account").file);
        assert_eq!(ws.login.leads(), Doing::LogIn);
        let dom = screen(&ws, &app());
        let mut order = Vec::new();
        ids_in_order(&dom, &["workspace-login-account", "workspace-login-log-in", "workspace-login-create", "workspace-login-cancel", "workspace-login-details"], &mut order);
        assert_eq!(order, ["workspace-login-account", "workspace-login-log-in", "workspace-login-create"], "phone: {phone}");
        ws.login.step = Step::Refused(Refusal::OtherKey);
        let dom = screen(&ws, &app());
        for id in ["workspace-login-problem", "workspace-login-log-in", "workspace-login-create"] {
            assert!(has_id(&dom, id), "phone: {phone}: {id}");
        }
        // while a press works there is its line and Cancel, and no button that would do nothing
        for (step, line) in [(Step::Working(Doing::LogIn), "workspace-login-works"), (Step::Working(Doing::Create), "workspace-login-works"), (Step::Asking(Doing::LogIn), "workspace-login-asks")] {
            ws.login.step = step;
            let dom = screen(&ws, &app());
            assert!(has_id(&dom, line) && has_id(&dom, "workspace-login-cancel"), "phone: {phone}: {line}");
            assert!(!has_id(&dom, "workspace-login-problem") && !has_id(&dom, "workspace-login-log-in") && !has_id(&dom, "workspace-login-create"), "phone: {phone}: {line}");
        }
    }
}
