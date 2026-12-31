use std::collections::BTreeSet;

use super::*;

#[test]
fn every_end_of_a_mail_has_words_of_its_own_and_only_one_is_good() {
    let all: Vec<(Level, &str)> = Kind::ALL.into_iter().map(Became::Known).chain([Became::NotKnown]).map(became).collect();
    assert_eq!(all.iter().map(|(_, key)| *key).collect::<BTreeSet<_>>().len(), Kind::ALL.len() + 1);
    assert_eq!(all.iter().filter(|(level, _)| *level == Level::Ok).map(|(_, key)| *key).collect::<Vec<_>>(), ["azworkspace-outside-sent"]);
}

#[test]
fn every_reason_of_a_refused_host_has_words_of_its_own() {
    let all: BTreeSet<&str> = hosts_command::Kind::ALL.into_iter().map(Why::Known).chain([Why::NotKnown]).map(why_not_reached).collect();
    assert_eq!(all.len(), hosts_command::Kind::ALL.len() + 1);
}

#[test]
fn the_words_of_the_mail_server_stand_behind_the_end() {
    assert_eq!(with_words("Sent", "250 ok"), "Sent: 250 ok");
    assert_eq!(with_words("Sent", ""), "Sent");
}

/// Everybody of the workspace may open the card. The address belongs to a customer of the site.
#[test]
fn the_address_of_a_held_mail_is_shown_only_to_somebody_who_may_change_the_mail_server() {
    let _words = crate::l10n::in_english();
    for mails in [1, 3] {
        let back = KeptBack::Mails { mails, at: 1_000, to: "anna@example.net".to_string() };
        let [sees, does_not] = [true, false].map(|may| kept_back_words(&back, 1_060, Address::for_whom(may)).unwrap());
        assert!(sees.contains("anna@example.net"), "{sees}");
        assert!(!does_not.contains('@') && does_not.contains("not sent"), "{does_not}");
    }
}
