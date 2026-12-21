//! The relay service under Account Settings, Sending: the key typed there, and when it is asked for.

use super::*;

fn relay_settings(preset: &str) -> SendSettings {
    SendSettings {
        route: SendRoute::Relay {
            preset: preset.to_string(),
            region: String::new(),
            login: String::new(),
        },
        ..SendSettings::default()
    }
}

fn editor(editing: bool, settings: SendSettings) -> AccountEditor {
    AccountEditor::create(AccountForm::default(), editing, settings)
}

fn index_of(id: &str) -> usize {
    relay::PRESETS.iter().position(|p| p.id == id).expect("a preset of this id")
}

#[test]
fn a_key_is_typed_only_for_the_relay_route() {
    let mut e = editor(false, SendSettings::default());
    e.sending.relay_key = String::from("  re_fake  ");
    assert!(e.relay_key_typed().is_none(), "the route is no relay: nothing goes to the keyring");
    e.sending.choose_route(3);
    assert_eq!(e.relay_key_typed().map(|k| k.expose().to_string()).as_deref(), Some("re_fake"));
    e.sending.relay_key = String::from("   ");
    assert!(e.relay_key_typed().is_none(), "spaces are no key");
}

#[test]
fn a_new_relay_account_needs_its_key_before_it_is_saved() {
    let _words = crate::l10n::in_english();
    let mut e = editor(false, SendSettings::default());
    e.sending.choose_route(3);
    e.sending.relay_preset = index_of("resend");
    assert_eq!(e.sending_settings().unwrap_err(), t("azmail-relay-enter-key"));
    e.sending.relay_key = String::from("re_fake");
    let saved = e.sending_settings().expect("the key is typed");
    assert!(matches!(saved.route, SendRoute::Relay { .. }));
    assert!(saved.relay_secret.is_none(), "the key is no part of the settings");
}

#[test]
fn a_saved_relay_keeps_its_key_until_the_service_changes() {
    let _words = crate::l10n::in_english();
    let mut e = editor(true, relay_settings("resend"));
    assert_eq!(e.sending.relay_service().map(|p| p.id), Some("resend"));
    assert!(!e.relay_key_missing(), "an empty field keeps the saved key");
    assert!(e.sending_settings().is_ok());
    e.sending.relay_preset = index_of("sendgrid");
    assert!(e.relay_key_missing(), "the saved key is another service's");
    assert_eq!(e.sending_settings().unwrap_err(), t("azmail-relay-enter-key"));
    e.sending.relay_key = String::from("SG.fake");
    assert!(e.sending_settings().is_ok());
}

#[test]
fn a_route_that_is_no_relay_never_asks_for_a_key() {
    let mut e = editor(true, relay_settings("resend"));
    e.sending.choose_route(0);
    assert!(!e.relay_key_missing());
    assert!(e.relay_key_typed().is_none());
}

#[test]
fn an_address_that_has_an_account_is_not_added_a_second_time() {
    let form = AccountForm {
        email: String::from("ada@example.org"),
        ..AccountForm::default()
    };
    let accounts = vec![form.to_account().expect("the servers are guessed from the address")];
    assert!(already_added(&accounts, " Ada@Example.org "), "in any case");
    assert!(!already_added(&accounts, "ben@example.org"));
    assert!(!already_added(&accounts, "ada@"), "no address yet");
}
