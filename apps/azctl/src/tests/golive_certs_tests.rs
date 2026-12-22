//! Certificates: the zone typed, when the switch-on is offered, and the step's status.

use super::*;
use crate::golive::StepState;

#[test]
fn a_typed_zone_is_a_dns_name_and_a_blank_one_keeps_the_kept_zone() {
    let _words = crate::l10n::in_english();
    assert_eq!(zone_input("  "), Ok(None));
    assert_eq!(zone_input("Acme.Example.NET."), Ok(Some("acme.example.net".to_string())));
    let why = zone_input("not a zone").unwrap_err();
    assert!(why.contains("not a zone") && !why.starts_with("azctl-"), "{why}");
}

fn doc(all_ok: bool, enabled: bool) -> CertSetupDoc {
    CertSetupDoc {
        env: "trial".into(),
        directory: String::new(),
        account_url: String::new(),
        zone: "acme.example.net".into(),
        resolver: String::new(),
        domains: vec!["s3.example.net".into()],
        secrets: Vec::new(),
        checks: Vec::new(),
        all_ok,
        enabled,
    }
}

#[test]
fn the_switch_is_offered_once_every_record_is_there_and_until_it_is_on() {
    assert!(!can_enable(None));
    assert!(!can_enable(Some(&doc(false, false))));
    assert!(can_enable(Some(&doc(true, false))));
    assert!(!can_enable(Some(&doc(true, true))));
}

#[test]
fn certificates_are_done_when_on_not_needed_without_a_server_else_to_do() {
    let _words = crate::l10n::in_english();
    assert_eq!(status(None).state, StepState::Unknown);
    let on = CertState {
        enabled: Some("s3.example.net".into()),
        servers: 1,
        ..CertState::default()
    };
    let st = status(Some(&on));
    assert_eq!(st.state, StepState::Done);
    assert!(st.detail.contains("s3.example.net"), "{}", st.detail);
    assert_eq!(status(Some(&CertState::default())).state, StepState::NotNeeded);
    let off = CertState {
        servers: 2,
        ..CertState::default()
    };
    assert_eq!(status(Some(&off)).state, StepState::ToDo);
}
