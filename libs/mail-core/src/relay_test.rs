//! The relay presets.

use super::*;

#[test]
fn every_preset_has_a_host_a_port_and_a_way_to_sign_in() {
    assert_eq!(PRESETS.len(), 8);
    let mut ids: Vec<&str> = PRESETS.iter().map(|p| p.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), PRESETS.len(), "the ids are unique");
    for p in PRESETS {
        assert!(!p.name.is_empty() && p.port > 0 && !p.secret.is_empty() && p.docs.starts_with("https://"), "{}", p.id);
        assert_eq!(p.host.contains("{region}"), p.regional, "{}", p.id);
        let port_protection = (p.port, p.protection);
        assert!(
            matches!(port_protection, (465, Protection::Implicit) | (587, Protection::StartTls)),
            "{}: port {} is {:?}",
            p.id,
            p.port,
            p.protection
        );
    }
}

#[test]
fn cloudflare_signs_in_as_api_token_over_tls_on_465() {
    let relay = preset("cloudflare").unwrap().relay("ada@example.org", "", "").unwrap();
    assert_eq!(relay.server, Server { host: String::from("smtp.mx.cloudflare.net"), port: 465 });
    assert_eq!((relay.protection, relay.username.as_str()), (Protection::Implicit, "api_token"));
}

#[test]
fn services_with_a_fixed_word_ignore_what_is_typed() {
    assert_eq!(preset("sendgrid").unwrap().relay("a@b.example", "", "ignored").unwrap().username, "apikey");
    assert_eq!(preset("resend").unwrap().relay("a@b.example", "", "").unwrap().username, "resend");
    assert_eq!(preset("mandrill").unwrap().relay("a@b.example", "", "").unwrap().username, "azlin");
}

#[test]
fn a_service_that_wants_the_users_own_login_says_so() {
    let brevo = preset("brevo").unwrap();
    assert_eq!(brevo.relay("a@b.example", "", " "), Err(RelayError::NoLogin));
    assert_eq!(brevo.relay("a@b.example", "", " me@b.example ").unwrap().username, "me@b.example");
}

#[test]
fn amazon_ses_names_its_host_by_region_and_refuses_a_region_that_is_none() {
    let ses = preset("ses").unwrap();
    assert_eq!(ses.relay("a@b.example", "", "AKIA").unwrap_err(), RelayError::NoRegion);
    assert_eq!(
        ses.relay("a@b.example", "EU-West-1", "AKIA").unwrap().server.host,
        "email-smtp.eu-west-1.amazonaws.com"
    );
    assert!(matches!(ses.relay("a@b.example", "eu.west/1", "AKIA"), Err(RelayError::BadRegion(_))));
    assert_eq!(RelayError::NoRegion.to_string(), "Enter the region of the service (for example eu-west-1).");
}

#[test]
fn the_answers_the_services_give_most_are_said_in_plain_words() {
    assert!(explain(451, "4.7.1").unwrap().contains("limit"));
    assert!(explain(535, "5.7.8").unwrap().contains("login"));
    assert!(explain(550, "5.7.1").unwrap().contains("verified"));
    assert_eq!(explain(250, "2.0.0"), None);
}

#[test]
fn an_unknown_preset_is_none() {
    assert!(preset("carrier-pigeon").is_none());
}
