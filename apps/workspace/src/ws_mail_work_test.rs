//! What the parts of the Sending tab share: the typed texts (the secrets among them), the buttons
//! that Enter presses, the sheet names and the state op.

use azul_storage::testing::TempDir;
use azworkspace_core::admin_model::sample;

use super::*;
use crate::ws::{Field, Services};

const NOWHERE: &str = "/azworkspace-test-nothing-is-written-here";

fn window() -> Ws {
    Ws::with(std::path::PathBuf::from(NOWHERE), sample(), Limits::default(), Services::sample(), None)
}

#[test]
fn the_secrets_among_the_drafts_print_as_stars_whether_filled_or_not() {
    let mut drafts = MailDrafts::default();
    drafts.set(MailField::Purpose, "Mail for my bakery");
    drafts.set(MailField::Token, "token-AAAA1111");
    drafts.set(MailField::OvhApp, "app-key-1234");
    drafts.set(MailField::OvhSecret, "secret-BBBB2222");
    drafts.set(MailField::OvhConsumer, "consumer-CCCC3333");
    drafts.set(MailField::RelayHost, "smtp.example.net");
    drafts.set(MailField::RelayUser, "sender");
    drafts.set(MailField::RelaySecret, "relay-DDDD4444");
    let shown = format!("{drafts:?}");
    for secret in ["token-AAAA1111", "secret-BBBB2222", "consumer-CCCC3333", "relay-DDDD4444"] {
        assert!(!shown.contains(secret), "{shown}");
    }
    assert_eq!(shown.matches("***").count(), 4, "{shown}");
    assert!(shown.contains("Mail for my bakery") && shown.contains("app-key-1234") && shown.contains("smtp.example.net"), "the texts that are no secret show");
    let empty = format!("{:?}", MailDrafts::default());
    assert_eq!(empty.matches("***").count(), 4, "{empty}");
}

#[test]
fn every_field_is_cut_to_what_it_may_hold_and_never_in_the_middle_of_a_character() {
    for (field, max) in [
        (MailField::Purpose, 200),
        (MailField::ContactName, 80),
        (MailField::Volume, 7),
        (MailField::Token, 256),
        (MailField::OvhApp, 256),
        (MailField::OvhSecret, 256),
        (MailField::OvhConsumer, 256),
        (MailField::OvhRegion, 8),
        (MailField::RelayHost, 253),
        (MailField::RelayUser, 256),
        (MailField::RelaySecret, 512),
    ] {
        let mut drafts = MailDrafts::default();
        drafts.set(field, &"ä".repeat(max + 50));
        assert_eq!(drafts.get(field).chars().count(), max, "{field:?}");
        drafts.set(field, "short");
        assert_eq!(drafts.get(field), "short", "{field:?}");
    }
}

#[test]
fn the_drafts_of_the_window_reach_the_fields_of_the_tab_and_the_others_are_not_touched() {
    let mut ws = window();
    ws.drafts.set(&Field::Mail(MailField::ContactName), "Ada Lovelace");
    assert_eq!(ws.drafts.get(&Field::Mail(MailField::ContactName)), "Ada Lovelace");
    assert_eq!(ws.drafts.get(&Field::Domain), "");
    assert_eq!(ws.drafts.mail.contact, "Ada Lovelace");
}

#[test]
fn enter_in_a_key_field_keeps_the_key_and_enter_in_the_other_fields_does_nothing() {
    for field in [MailField::Token, MailField::OvhApp, MailField::OvhSecret, MailField::OvhConsumer, MailField::OvhRegion] {
        assert!(matches!(enter(field), Some(Act::Mail(MailAct::Port25(Port25Act::SaveKey)))), "{field:?}");
    }
    for field in [MailField::Purpose, MailField::ContactName, MailField::Volume] {
        assert!(enter(field).is_none(), "{field:?}");
    }
}

#[test]
fn enter_in_a_field_of_a_relay_tests_the_relay_and_never_switches_it_on() {
    for field in [MailField::RelayHost, MailField::RelayUser, MailField::RelaySecret] {
        assert!(matches!(enter(field), Some(Act::Mail(MailAct::Relay(RelayAct::Test)))), "{field:?}");
    }
}

#[test]
fn what_was_typed_for_a_relay_is_forgotten_together_and_what_was_typed_for_a_ticket_stays() {
    let mut drafts = MailDrafts::default();
    drafts.set(MailField::Purpose, "Mail for my bakery");
    drafts.set(MailField::RelayHost, "smtp.example.net");
    drafts.set(MailField::RelayUser, "sender");
    drafts.set(MailField::RelaySecret, "relay-DDDD4444");
    drafts.clear_relay();
    for field in [MailField::RelayHost, MailField::RelayUser, MailField::RelaySecret] {
        assert!(drafts.get(field).is_empty(), "{field:?}");
    }
    assert_eq!(drafts.get(MailField::Purpose), "Mail for my bakery");
}

#[test]
fn the_sheet_has_a_name_for_the_state_op_and_a_title_that_is_a_key() {
    let _words = crate::l10n::in_english();
    assert_eq!(name(&MailSheet::Ticket), "port25-ticket");
    let ws = window();
    let (title, _dom) = sheet(&ws, &RefAny::new(()), &MailSheet::Ticket);
    assert_eq!(title, "azworkspace-port25-send-title");
    assert_eq!(name(&MailSheet::Relay), "mail-relay");
    let (title, _dom) = sheet(&ws, &RefAny::new(()), &MailSheet::Relay);
    assert_eq!(title, "azworkspace-relay-sheet-title");
}

#[test]
fn a_new_window_knows_nothing_and_one_on_a_folder_reads_what_was_saved() {
    let dir = TempDir::create();
    assert_eq!(MailUi::open(&dir.0), MailUi::default());
    let saved = ws_port25::Saved { server: "srv-1".to_string(), provider: Some("linode".to_string()), ..ws_port25::Saved::default() };
    std::fs::write(dir.0.join(ws_port25::FILE), serde_json::to_string(&saved).expect("json")).expect("written");
    assert_eq!(MailUi::open(&dir.0).port25.saved, saved);
}

#[test]
fn the_timer_asks_for_nothing_in_a_sample_run_and_the_state_op_starts_at_not_looked() {
    let ws = window();
    assert!(due(&ws, azul_appkit::update::unix_now() + 10 * 3600).is_none());
    assert!(lines(&ws).is_empty());
    assert_eq!(state_json(&ws)["port25"]["shown"], "not-looked");
}

#[test]
fn a_press_on_a_server_without_its_key_starts_no_look_and_says_why() {
    let mut ws = window();
    let mut out = Vec::new();
    reduce(&mut ws, MailAct::Port25(Port25Act::Probe), &mut out);
    assert!(out.is_empty(), "the sample server has no key yet: no look is made");
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-port25-needs-server"));
    assert_eq!(ws.running, 0);
}
