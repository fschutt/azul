//! Sending through a relay service: the target a mail signs in to.

use super::*;
use crate::submit::SubmitSecurity;

fn with_key(key: &str) -> SendSettings {
    SendSettings {
        route: SendRoute::Relay {
            preset: String::from("resend"),
            region: String::new(),
            login: String::new(),
        },
        relay_secret: Some(Secret::new(key.to_string())),
        ..SendSettings::default()
    }
}

#[test]
fn a_preset_makes_the_target_with_its_server_its_protection_and_its_fixed_login() {
    let settings = with_key("re_abc");
    let target = relay_target("ada@example.org", &settings, "resend", "", "", "ada@example.org").unwrap();
    assert_eq!((target.host.as_str(), target.port), ("smtp.resend.com", 465));
    assert_eq!(target.security, SubmitSecurity::ImplicitTls);
    assert_eq!(target.username, "resend");
    assert_eq!(target.secret.expose(), "re_abc");
}

#[test]
fn a_preset_that_starts_with_starttls_says_so() {
    let settings = with_key("k");
    let target = relay_target("ada@example.org", &settings, "brevo", "", "login@example.org", "ada@example.org").unwrap();
    assert_eq!(target.security, SubmitSecurity::StartTls);
    assert_eq!(target.username, "login@example.org");
}

#[test]
fn a_region_a_login_and_a_key_that_are_missing_make_the_mail_wait_with_the_reason() {
    let settings = with_key("k");
    let no_region = relay_target("a", &settings, "ses", "", "", "ada@example.org").unwrap_err();
    assert!(no_region.contains("region"), "{no_region}");
    let no_login = relay_target("a", &settings, "brevo", "", "", "ada@example.org").unwrap_err();
    assert!(no_login.contains("login"), "{no_login}");
    let none = SendSettings { relay_secret: None, ..with_key("") };
    let no_key = relay_target("ada@example.org", &none, "resend", "", "", "ada@example.org").unwrap_err();
    assert!(no_key.contains("Resend") && no_key.contains("AzMail/ada@example.org/relay"), "{no_key}");
    let unknown = relay_target("a", &settings, "nothing", "", "", "ada@example.org").unwrap_err();
    assert!(unknown.contains("not one this version"), "{unknown}");
}

#[test]
fn the_route_is_saved_by_its_preset_and_the_key_never() {
    let settings = SendSettings {
        route: SendRoute::Relay {
            preset: String::from("ses"),
            region: String::from("eu-west-1"),
            login: String::from("AKIA"),
        },
        relay_secret: Some(Secret::new(String::from("secret-key"))),
        ..SendSettings::default()
    };
    let text = serde_json::to_string(&settings).unwrap();
    assert!(text.contains(r#""kind":"relay""#) && text.contains("eu-west-1") && text.contains("AKIA"), "{text}");
    assert!(!text.contains("secret-key"), "the key is never written");
    let back: SendSettings = serde_json::from_str(&text).unwrap();
    assert_eq!(back.route, settings.route);
    assert!(back.relay_secret.is_none());
    // A relay that needs no region or login saves neither.
    let plain = serde_json::to_string(&with_key("k")).unwrap();
    assert!(!plain.contains("region") && !plain.contains("login"), "{plain}");
}

#[test]
fn the_key_of_the_relay_has_its_own_keyring_entry() {
    assert_eq!(relay_keyring_key("ada@example.org"), "AzMail/ada@example.org/relay");
    assert_ne!(relay_keyring_key("ada@example.org"), dkim_keyring_key("ada@example.org"));
    assert_ne!(relay_keyring_key("ada@example.org"), account::keyring_key("ada@example.org"));
}
