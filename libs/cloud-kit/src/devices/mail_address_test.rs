//! The entries are real ones. Who is heard and who is not is tested where the log is read (`enroll/app_entry_test.rs` in `azlin-client`).

use std::collections::BTreeSet;

use azlin_client::{
    enroll::{NewAccount, WithKey},
    new_keys::names::{EntryNames, Name},
};
use azlin_keys::strong::recovery::WayForm;
use azlin_seams::{AccountKind, Stamp};
use azlin_teamlog::TrustedKeys;
use azlin_wire::verbs::{TeamChange, TeamRow};

use super::*;

fn at(minute: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + 60 * minute)
}

fn takes(team: &mut TeamLog, change: &TeamChange, time: Stamp) {
    for entry in change.entries.as_slice() {
        let row = TeamRow {
            seq: team.next().unwrap(),
            time,
            entry: entry.clone(),
        };
        team.take(&[row], time).unwrap();
    }
}

/// Bob reads the same log as Anna. He gets the server of his domain and types no name of it.
#[test]
fn a_colleague_finds_the_mail_server() {
    let who = EntryNames::Person {
        name: Name::new("Anna").unwrap(),
        mail: None,
        device: None,
    };
    let anna = NewAccount::draw(AccountKind::Team, &who, at(0), &mut OsEntropy).unwrap();
    let mut team = TeamLog::new(anna.account(), TrustedKeys::none());
    let opens = anna.first_change(WayForm::ForTests, &mut OsEntropy);
    takes(&mut team, &opens.unwrap(), at(0));
    assert_eq!(address_in(&team), AddressIs::Nowhere);

    let mut tells = |body: Vec<u8>, now: Stamp| {
        let stored = BTreeSet::new();
        let inside = WithKey::of(&team, anna.first_device(), anna.person(), &stored, now);
        let told = tell_the_team(&inside.unwrap(), &name().unwrap(), body, &mut OsEntropy);
        takes(&mut team, &told.unwrap(), now);
        address_in(&team)
    };
    let address = MailAddress::of("Example.org", None).unwrap();
    assert_eq!(address.send.host, "mail.example.org");
    assert!(address.has("Bob@example.org") && address.has("bob@EXAMPLE.org"));
    for other in ["bob@example.org.evil.example", "bob@mail.example.org", "bob"] {
        assert!(!address.has(other), "{other}");
    }
    let found = AddressIs::At(address.clone());
    assert_eq!(tells(address.written().unwrap(), at(1)), found);

    let later = br#"{"format":2,"servers":[]}"#;
    let newer = AddressIs::NotReadable(BadAddress::Newer { format: 2 });
    assert_eq!(tells(later.to_vec(), at(2)), newer);
    assert_eq!(tells(Vec::new(), at(3)), AddressIs::Nowhere);
}

/// AzMail connects to what stands there.
#[test]
fn what_is_no_name_of_a_server_is_refused_before_it_is_written_and_when_it_is_read() {
    for wrong in ["", "mail", "203.0.113.7", "mail example.org", "-a.example.org", "müller.example", "a..example.org", "user@example.org"] {
        let host = MailAddress::of("example.org", Some(wrong));
        assert_eq!(host, Err(BadAddress::NoHost(wrong.to_string())));
        assert!(MailAddress::of(wrong, Some("mail.example.org")).is_err());
    }
    let good = MailAddress::of("example.org", Some("mx1.example.net.")).unwrap();
    let text = String::from_utf8(good.written().unwrap()).unwrap();
    assert_eq!(MailAddress::read(text.as_bytes()), Ok(good));
    for (from, to) in [("mx1.example.net", "mx1 example.net"), ("465", "0"), ("\"tls\"", "\"none\""), ("domain", "city")] {
        assert!(text.contains(from), "{from}");
        assert!(MailAddress::read(text.replace(from, to).as_bytes()).is_err(), "{to}");
    }
}
