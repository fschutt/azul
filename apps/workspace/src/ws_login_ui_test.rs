//! The login screen as it is drawn: the art beside the form on a desktop and above it on a phone, the two buttons.

use std::path::PathBuf;

use azworkspace_core::{account::create_now, admin_model::Workspace, key_store::MemoryKeyStore, limits::Limits, words::Words};

use super::*;
use crate::{has_id, ws::Services};

/// The day of the tests: the lord in the blue robe of April.
static DAY: (u32, u32) = (4, 14);

fn app() -> RefAny {
    RefAny::new(())
}

/// A window on the login screen, as a real start shows it.
fn window(phone: bool) -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    ws.login = LoginUi { required: true, day: DAY, ..LoginUi::default() };
    ws.phone = phone;
    ws.login_art = ws_login_art::decode(ws_login_art::of(DAY.0, DAY.1));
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
fn a_desktop_shows_the_art_and_the_name_on_the_left_and_the_form_on_the_right() {
    let _english = crate::l10n::in_english();
    let dom = screen(&window(false), &app());
    for id in [ID, "workspace-login-panel", "workspace-login-name", "workspace-login-art", "workspace-login-caption", "workspace-login-form", "workspace-login-create", "workspace-login-log-in"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-login-band"));
    assert!(!has_id(&dom, "workspace-login-account"), "no account file: no account label");
    let mut order = Vec::new();
    ids_in_order(&dom, &["workspace-login-panel", "workspace-login-form"], &mut order);
    assert_eq!(order, ["workspace-login-panel", "workspace-login-form"], "the art comes first: it is the left side");
}

#[test]
fn a_phone_shows_the_art_and_the_name_at_the_top_and_the_form_at_the_bottom() {
    let _english = crate::l10n::in_english();
    let dom = screen(&window(true), &app());
    for id in ["workspace-login-band", "workspace-login-name", "workspace-login-art", "workspace-login-form", "workspace-login-create", "workspace-login-log-in"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-login-panel"));
    let mut order = Vec::new();
    ids_in_order(&dom, &["workspace-login-band", "workspace-login-form"], &mut order);
    assert_eq!(order, ["workspace-login-band", "workspace-login-form"], "the art comes first: it is the top");
}

#[test]
fn the_screen_says_the_name_the_caption_of_the_month_and_the_two_buttons_and_nothing_else() {
    let _english = crate::l10n::in_english();
    for phone in [false, true] {
        let mut said = Vec::new();
        texts(&screen(&window(phone), &app()), &mut said);
        let may_say = ["April · Limbourg brothers", "Azlin Workspace", "Create Account", "Sign in"];
        for text in &said {
            assert!(text.trim().is_empty() || may_say.contains(&text.as_str()), "phone: {phone}: {text:?} is said");
        }
        for must in ["April · Limbourg brothers", "Azlin Workspace"] {
            assert!(said.iter().any(|text| text == must), "phone: {phone}: {must:?} is not said: {said:?}");
        }
    }
}

#[test]
fn the_month_picks_the_figure_and_its_caption() {
    let _english = crate::l10n::in_english();
    let mut ws = window(false);
    ws.login.day = (11, 19);
    let mut said = Vec::new();
    texts(&screen(&ws, &app()), &mut said);
    assert!(said.iter().any(|t| t == "November · Limbourg brothers"), "{said:?}");
    assert!(!said.iter().any(|t| t.starts_with("April")), "{said:?}");
}

#[test]
fn without_the_picture_the_side_of_the_art_is_the_ground_with_the_name() {
    let _english = crate::l10n::in_english();
    let mut ws = window(false);
    ws.login_art = None;
    let dom = screen(&ws, &app());
    assert!(has_id(&dom, "workspace-login-panel") && has_id(&dom, "workspace-login-name"));
    assert!(!has_id(&dom, "workspace-login-art"));
}

#[test]
fn a_known_account_is_named_and_a_refusal_has_its_reason() {
    let _english = crate::l10n::in_english();
    let mut ws = window(false);
    let store = MemoryKeyStore::new();
    ws.login.file = Some(create_now(&store, 1_800_000_000).expect("an account").file);
    assert_eq!(ws.login.leads(), Doing::LogIn);
    let dom = screen(&ws, &app());
    assert!(has_id(&dom, "workspace-login-account"));
    let mut order = Vec::new();
    ids_in_order(&dom, &["workspace-login-create", "workspace-login-log-in"], &mut order);
    assert_eq!(order, ["workspace-login-log-in", "workspace-login-create"], "the device knows its account: Sign in leads");
    ws.login.step = Step::Refused(Words::new("azworkspace-login-other-key"));
    assert!(has_id(&screen(&ws, &app()), "workspace-login-problem"));
    // while a press works the buttons wait, and no line is added
    ws.login.step = Step::Working(Doing::LogIn);
    let dom = screen(&ws, &app());
    assert!(!has_id(&dom, "workspace-login-problem"));
    assert!(has_id(&dom, "workspace-login-create") && has_id(&dom, "workspace-login-log-in"));
}
