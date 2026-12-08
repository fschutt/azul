//! The relay service in the "Sending" section's form: what it shows, what it saves, what it refuses.

use super::*;

fn preset_index(id: &str) -> usize {
    relay::PRESETS.iter().position(|p| p.id == id).expect("a preset of this id")
}

fn relay_form(id: &str) -> SendingForm {
    let mut form = SendingForm::default();
    form.choose_route(3);
    form.relay_preset = preset_index(id);
    form
}

#[test]
fn the_page_offers_the_relay_as_its_fourth_route() {
    assert_eq!(ROUTE_CHOICES.len(), 4);
    assert_eq!(ROUTE_CHOICES[3], "azmail-route-relay");
    let mut form = SendingForm::default();
    form.choose_route(3);
    assert!(form.relay && !form.smtp && !form.submission);
    assert_eq!(form.route_index(), 3);
    form.choose_route(1);
    assert!(!form.relay && form.smtp);
    assert_eq!(form.route_index(), 1);
}

#[test]
fn a_service_without_region_or_login_saves_only_its_id() {
    let _words = crate::l10n::in_english();
    let applied = relay_form("resend").apply(&SendSettings::default()).expect("resend needs nothing typed");
    assert_eq!(
        applied.route,
        SendRoute::Relay {
            preset: String::from("resend"),
            region: String::new(),
            login: String::new(),
        }
    );
    assert_eq!(describe(&applied), "Through Resend (relay service)");
}

#[test]
fn what_the_form_types_for_a_regional_service_is_saved_in_lower_case() {
    let _words = crate::l10n::in_english();
    let mut form = relay_form("ses");
    form.relay_region = String::from("  EU-West-1 ");
    form.relay_login = String::from("ses-smtp-user");
    let applied = form.apply(&SendSettings::default()).expect("a region and a login are typed");
    assert_eq!(
        applied.route,
        SendRoute::Relay {
            preset: String::from("ses"),
            region: String::from("eu-west-1"),
            login: String::from("ses-smtp-user"),
        }
    );
    let shown = SendingForm::from_settings(&applied);
    assert!(shown.relay && !shown.smtp && !shown.submission);
    assert_eq!(shown.relay_service().map(|p| p.id), Some("ses"));
    assert_eq!(shown.relay_region, "eu-west-1");
}

#[test]
fn a_typed_login_is_saved_only_for_a_service_that_wants_it() {
    let _words = crate::l10n::in_english();
    let typed = relay::PRESETS
        .iter()
        .find(|p| p.login == relay::Login::Typed)
        .expect("a preset that wants the login typed");
    let mut form = relay_form(typed.id);
    form.relay_region = String::from("eu-west-1");
    form.relay_login = String::from(" ada-smtp ");
    let Ok(applied) = form.apply(&SendSettings::default()) else {
        panic!("a login and a region are typed");
    };
    match applied.route {
        SendRoute::Relay { login, .. } => assert_eq!(login, "ada-smtp"),
        other => panic!("not a relay: {other:?}"),
    }
    let mut other = relay_form("resend");
    other.relay_login = String::from("left over from another service");
    match other.apply(&SendSettings::default()).map(|s| s.route) {
        Ok(SendRoute::Relay { login, .. }) => assert_eq!(login, "", "a login of another service is dropped"),
        other => panic!("not a relay: {other:?}"),
    }
}

#[test]
fn what_is_missing_is_said_in_the_window_s_words() {
    let _words = crate::l10n::in_english();
    let regional = relay_form("ses");
    assert_eq!(
        regional.apply(&SendSettings::default()).unwrap_err(),
        azul_appkit::l10n::t("azmail-relay-enter-region")
    );
    let mut wrong = relay_form("ses");
    wrong.relay_region = String::from("eu west");
    let said = wrong.apply(&SendSettings::default()).unwrap_err();
    assert!(said.contains("eu west"), "the region is named: {said}");
    if let Some(typed) = relay::PRESETS.iter().find(|p| p.login == relay::Login::Typed) {
        let mut form = relay_form(typed.id);
        form.relay_region = String::from("eu-west-1");
        assert_eq!(
            form.apply(&SendSettings::default()).unwrap_err(),
            azul_appkit::l10n::t("azmail-relay-enter-login")
        );
    }
    let mut none = SendingForm::default();
    none.choose_route(3);
    none.relay_preset = relay::PRESETS.len();
    assert_eq!(
        none.apply(&SendSettings::default()).unwrap_err(),
        azul_appkit::l10n::t("azmail-relay-choose-service")
    );
}

#[test]
fn the_relay_keeps_every_other_setting_and_needs_no_check_of_the_account_server() {
    let _words = crate::l10n::in_english();
    let settings = SendSettings {
        helo_name: String::from("mail.example.org"),
        direct_port: 2526,
        ..SendSettings::default()
    };
    let applied = relay_form("resend").apply(&settings).expect("resend");
    assert_eq!(applied.helo_name, "mail.example.org");
    assert_eq!(applied.direct_port, 2526);
    assert_eq!(check_submission(&applied, "smtp.example.org", 25), Ok(()));
}

#[test]
fn a_relay_that_is_no_preset_of_this_version_is_shown_by_its_id() {
    let _words = crate::l10n::in_english();
    let settings = SendSettings {
        route: SendRoute::Relay {
            preset: String::from("from-a-later-version"),
            region: String::new(),
            login: String::new(),
        },
        ..SendSettings::default()
    };
    assert_eq!(describe(&settings), "Through from-a-later-version (relay service)");
}
