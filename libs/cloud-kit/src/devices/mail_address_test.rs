//! The entries are real ones. Who is heard and who is not is tested where the log is read (`enroll/app_entry_test.rs` in `azlin-client`).

use std::collections::BTreeSet;

use azlin_client::{
    enroll::{tell_the_team, NewAccount, WithKey},
    new_keys::names::{EntryNames, Name},
    signed_in::TeamLog,
};
use azlin_keys::strong::recovery::WayForm;
use azlin_seams::{AccountKind, OsEntropy, Stamp};
use azlin_teamlog::{AppName, TrustedKeys};
use azlin_wire::verbs::{TeamChange, TeamRow};

use super::{super::team_note::note_in, *};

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

fn name() -> AppName {
    AppName::new(NAME).unwrap()
}

fn address_in(team: &TeamLog) -> AddressIs {
    AddressIs::read(note_in(team, &name()))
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
        let told = tell_the_team(&inside.unwrap(), &name(), body, &mut OsEntropy);
        takes(&mut team, &told.unwrap(), now);
        address_in(&team)
    };
    let address = MailAddress::of("Example.org", None).unwrap();
    assert_eq!(address.send.host, "mail.example.org");
    assert!(address.has("Bob@example.org") && address.has("bob@EXAMPLE.org"));
    for other in ["bob@example.org.evil.example", "bob@mail.example.org", "bob"] {
        assert!(!address.has(other), "{other}");
    }
    let found = AddressIs::At(vec![address]);
    assert_eq!(tells(found.written().unwrap(), at(1)), found);

    let later = br#"{"format":2,"places":[]}"#;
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
    let good = AddressIs::At(vec![MailAddress::of("example.org", Some("mx1.example.org.")).unwrap()]);
    let text = String::from_utf8(good.written().unwrap()).unwrap();
    assert_eq!(AddressIs::read(Some(text.as_bytes())), good);
    for (from, to) in [("mx1.example.org", "mx1 example.org"), ("465", "0"), ("\"tls\"", "\"none\""), ("domain", "city")] {
        assert!(text.contains(from), "{from}");
        let read = AddressIs::read(Some(text.replace(from, to).as_bytes()));
        assert!(matches!(read, AddressIs::NotReadable(_)), "{to}: {read:?}");
    }
}

/// AzMail gives a password only to a server at the domain of the address. An admin hears that before he writes another one.
#[test]
fn a_server_that_is_not_at_the_domain_is_refused_before_it_is_written() {
    for elsewhere in ["mail.example.net", "mail.evil-example.org", "example.net"] {
        let refused = MailAddress::of("example.org", Some(elsewhere));
        assert!(matches!(refused, Err(BadAddress::Elsewhere { .. })), "{refused:?}");
    }
    for there in ["example.org", "mx.eu.example.org"] {
        assert!(MailAddress::of("example.org", Some(there)).is_ok(), "{there}");
    }
}

/// Two admins write the servers of two domains. Neither of them takes the other one out.
#[test]
fn each_domain_has_a_server_of_its_own() {
    let org = MailAddress::of("example.org", None).unwrap();
    let de = MailAddress::of("example.de", None).unwrap();
    let moved = MailAddress::of("example.org", Some("mx.example.org")).unwrap();
    let both = [&org, &de].into_iter().fold(AddressIs::Nowhere, |is, server| {
        is.with(&MailChange::At(server.clone())).unwrap()
    });
    assert_eq!(both, AddressIs::At(vec![de.clone(), org]));
    let then = both.with(&MailChange::At(moved.clone())).unwrap();
    assert_eq!(then, AddressIs::At(vec![de.clone(), moved]));
    let then = then.with(&MailChange::Not(String::from("Example.org"))).unwrap();
    assert_eq!(then, AddressIs::At(vec![de.clone()]));
    let last = then.clone().with(&MailChange::Not(String::from("example.de")));
    assert_eq!(last, Ok(AddressIs::Nowhere));
    assert_eq!(then.with(&MailChange::None), Ok(AddressIs::Nowhere));

    // What only a later version can read is not written over, unless the person says that there is no server any more.
    let newer = || AddressIs::NotReadable(BadAddress::Newer { format: 2 });
    assert!(newer().with(&MailChange::At(de.clone())).is_err());
    assert_eq!(newer().with(&MailChange::None), Ok(AddressIs::Nowhere));
    let broken = AddressIs::NotReadable(BadAddress::NoAddress);
    assert_eq!(broken.with(&MailChange::At(de.clone())), Ok(AddressIs::At(vec![de])));
}
