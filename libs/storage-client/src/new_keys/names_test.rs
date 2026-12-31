//! The names in the team log: what is sealed, what a server sees, and who reads them.

use std::collections::BTreeSet;

use azlin_keys::strong::{names::NamesKey, recovery::WayForm, KeyBundle};
use azlin_regbase::Written;
use azlin_seams::{AccountKind, KeyId, MemberId, Secret, Stamp};
use azlin_teamlog::{About, Signer};
use azlin_wire::{
    values::Setting,
    verbs::{KeyOf, MissingWrap, TeamChange, WrapKind},
};

use super::{
    names::{
        names_key_for, BadName, EntryNames, Name, Names, Naming, NoNameNow, NoNames, NAME_MOST,
    },
    space_test::{at, drawn, key_of, name, Anna},
};
use crate::{
    enroll::{
        rename_device, rename_member, Inside, InvitedAs, MailBeside, NewInvitation, NewPerson,
        NoEntry, OwnDevice, SeenAnswer,
    },
    signed_in::OpensWith,
};

impl Anna {
    /// The names as somebody reads them who has these keys.
    fn names_for(&self, member: MemberId, keys: &[&KeyBundle], now: Stamp) -> Names {
        let person = OpensWith::new(member, keys.iter().copied()).unwrap();
        Names::read(&self.log(now), &person, &self.wraps, now)
    }

    /// A server names these keys as those that miss the key of the names, and the phone seals it to them, when the log says so
    /// too. The answer is to whom.
    fn gives_the_names_to(&mut self, keys: &[&KeyBundle], now: Stamp) -> Vec<KeyId> {
        let missing = keys.iter().map(|key| MissingWrap {
            kind: WrapKind::Names,
            recipient: key_of(key),
        });
        let missing: Vec<_> = missing.collect();
        let mine: Vec<_> = self.person.iter().collect();
        let names = self.names_for(self.new.member(), &mine, now);
        let parts = self.reads_the_team(now, |lists| {
            lists.names_key_for_others(names.key().unwrap(), &missing, &mut drawn(41))
        });
        let parts = parts.unwrap().into_iter();
        let wraps: Vec<_> = parts.flat_map(|part| part.keys.into_vec()).collect();
        let to = wraps.iter().map(|wrap| wrap.recipient).collect();
        self.wraps.extend(wraps);
        to
    }

    /// Anna's phone invites Bob by his name, compares the words with him, and he comes in at once.
    pub(super) fn lets_bob_in(&mut self, now: Stamp) -> NewPerson {
        let new = NewInvitation::draw(InvitedAs::Member, BTreeSet::new(), &mut drawn(42)).unwrap();
        let new = new.named(name("Bob Kurz"), Some(name("bob@example.org")));
        let mine: Vec<_> = self.person.iter().collect();
        let names = self.names_for(self.new.member(), &mine, now);
        let log = self.log(now);
        let inside = Inside::of(&log, self.phone(), now)
            .unwrap()
            .with_names(&names);
        let change = new.change(&inside, &mut drawn(43)).unwrap();
        self.team_takes(&change, now);
        let invitation = new.invitation(&self.log(now).at(now)).unwrap();
        let bob = NewPerson::draw(invitation, &mut drawn(44)).unwrap();
        let answer = bob.answer().unwrap().squares().unwrap().join("\n");
        let seen = SeenAnswer::from_text(&answer).unwrap().same_words();
        let welcome = self.phone_says(now, |inside| seen.welcome(inside, &mut drawn(45)).unwrap());
        let change = bob.change(&welcome, WayForm::ForTests, &mut drawn(46));
        let change = change.unwrap();
        self.team_takes(&change, now);
        self.wraps.extend(change.keys.into_vec());
        bob
    }
}

/// Anna and Bob. Both of them read the names.
fn with_bob() -> (Anna, NewPerson) {
    let mut anna = Anna::with_plans_in(AccountKind::Family);
    let bob = anna.lets_bob_in(at(110));
    anna.gives_the_names_to(&[bob.person()], at(120));
    (anna, bob)
}

/// The names as Bob's laptop shows them.
fn bob_sees(anna: &Anna, bob: &NewPerson, now: Stamp) -> Names {
    anna.names_for(bob.invitation().member, &[bob.person()], now)
}

/// Anna gives Bob another name.
fn renames_bob(
    anna: &Anna,
    bob: &NewPerson,
    to: &str,
    mail: MailBeside,
    now: Stamp,
) -> Result<TeamChange, NoEntry> {
    let names = bob_sees(anna, bob, now);
    let log = anna.log(now);
    let inside = Inside::of(&log, anna.phone(), now)?;
    let member = bob.invitation().member;
    let order = rename_member(&member, name(to), mail, &names, &inside, &mut drawn(51))?;
    Ok(order.for_another().unwrap())
}

/// The names that the newest entry of the log gives.
fn newest(anna: &Anna, names: &Names, now: Stamp) -> Naming {
    let entry = anna.log(now).place().unwrap().seq;
    names.named_in(entry).unwrap().clone()
}

/// Bob marries. Everybody sees his new name, and his address stays until Anna takes it out.
#[test]
fn a_new_name_counts_and_the_list_says_what_was_there_before() {
    let (mut anna, bob) = with_bob();
    let member = bob.invitation().member;
    let change = renames_bob(&anna, &bob, "Bob Lang", MailBeside::Stays, at(130)).unwrap();
    anna.team_takes(&change, at(130));
    let names = bob_sees(&anna, &bob, at(131));
    assert_eq!(names.person(&member), Some(&name("Bob Lang")));
    assert_eq!(names.mail(&member), Some(&name("bob@example.org")));
    let naming = names.naming(&About::Member(member)).unwrap();
    assert_eq!(*naming, newest(&anna, &names, at(131)));
    let by = Signer::Device(anna.phone().id());
    assert_eq!((naming.since, naming.by), (at(130), by));
    assert_eq!(naming.before, Some(name("Bob Kurz")));
    assert_eq!(naming.now, Ok(name("Bob Lang")));

    let change = renames_bob(&anna, &bob, "Bob Lang", MailBeside::Goes, at(140)).unwrap();
    anna.team_takes(&change, at(140));
    let names = bob_sees(&anna, &bob, at(141));
    assert_eq!(names.person(&member), Some(&name("Bob Lang")));
    assert_eq!(names.mail(&member), None);
}

/// Bob came in by an invitation, and his laptop had no key of the names then. Now it has, and he gives it a name. Anna does not do that for him,
/// and he does not call himself "Anna Weiss".
#[test]
fn a_person_names_his_devices_and_not_himself() {
    let (mut anna, bob) = with_bob();
    let now = at(130);
    let laptop = bob.first_device();
    let names = bob_sees(&anna, &bob, now);
    assert_eq!(names.device(&laptop.id()), None);
    let log = anna.log(now);
    let named_by = |device: &OwnDevice, names: &Names| {
        let inside = Inside::of(&log, device, now).unwrap();
        let called = name("Bobs Laptop");
        rename_device(&laptop.id(), called, names, &inside, &mut drawn(52))
    };
    let by_anna = named_by(anna.phone(), &names);
    assert!(matches!(by_anna, Err(NoEntry::Refused(_))), "{by_anna:?}");
    let without_key = named_by(laptop, &Names::default());
    assert_eq!(without_key, Err(NoEntry::Names(NoNames::NoKey)));

    let inside = Inside::of(&log, laptop, now).unwrap();
    let (member, taken) = (bob.invitation().member, name("Anna Weiss"));
    let mail = MailBeside::Stays;
    let himself = rename_member(&member, taken, mail, &names, &inside, &mut drawn(53));
    assert!(matches!(himself, Err(NoEntry::Refused(_))), "{himself:?}");

    let change = named_by(laptop, &names).unwrap();
    anna.team_takes(&change, now);
    let names = bob_sees(&anna, &bob, at(131));
    assert_eq!(names.device(&laptop.id()), Some(&name("Bobs Laptop")));
    let naming = newest(&anna, &names, at(131));
    assert_eq!(naming.about, About::Device(laptop.id()));
    assert_eq!(naming.by, Signer::Device(laptop.id()));
    assert_eq!((naming.before, naming.now), (None, Ok(name("Bobs Laptop"))));
}

/// Somebody has broken into a server and wants Bob to be shown as before. The entry is signed, so he can only leave out the sealed name beside
/// it. Then the list shows no name, and it can say why.
#[test]
fn a_new_name_that_a_server_keeps_back_brings_the_old_one_not_back() {
    let (mut anna, bob) = with_bob();
    let member = bob.invitation().member;
    let change = renames_bob(&anna, &bob, "Bob Lang", MailBeside::Stays, at(130)).unwrap();
    let mut entries = change.entries.into_vec();
    for entry in &mut entries {
        entry.names = Setting::Unset;
    }
    anna.log_gets(&entries, at(130));
    let names = bob_sees(&anna, &bob, at(131));
    assert_eq!(names.person(&member), None);
    assert_eq!(names.mail(&member), None);
    let kept_back = NoNameNow::KeptBack;
    assert_eq!(names.not_shown(&About::Member(member)), Some(kept_back));
    let naming = newest(&anna, &names, at(131));
    assert_eq!(naming.before, Some(name("Bob Kurz")));
    assert_eq!(naming.now, Err(kept_back));

    // His address would be gone with the next name, so nobody says that it stays.
    let stays = renames_bob(&anna, &bob, "Bob Lang", MailBeside::Stays, at(140));
    assert_eq!(stays.err(), Some(NoEntry::Names(NoNames::KeptBack)));
    let mail = MailBeside::Becomes(name("bob.lang@example.org"));
    let change = renames_bob(&anna, &bob, "Bob Lang", mail, at(140)).unwrap();
    anna.team_takes(&change, at(140));
    let names = bob_sees(&anna, &bob, at(141));
    assert_eq!(names.person(&member), Some(&name("Bob Lang")));
    assert_eq!(names.not_shown(&About::Member(member)), None);
}

/// Bob comes into the account. From then on any device that has the key of the names seals it to him, and he sees who is there.
#[test]
fn the_second_person_reads_the_names() {
    let mut anna = Anna::with_plans_in(AccountKind::Family);
    let bob = anna.lets_bob_in(at(110));
    let member = bob.invitation().member;
    let of_anna = anna.new.member();
    let sees = |anna: &Anna| anna.names_for(member, &[bob.person()], at(120));
    assert_eq!(sees(&anna).person(&of_anna), None);

    let stranger = KeyBundle::generate(&mut drawn(47)).unwrap();
    let to = anna.gives_the_names_to(&[bob.person(), &stranger], at(120));
    assert_eq!(to, [key_of(bob.person())], "the log names no stranger");
    let names = sees(&anna);
    assert_eq!(names.person(&of_anna), Some(&name("Anna Weiss")));
    assert_eq!(names.mail(&of_anna), Some(&name("anna@example.org")));
    let phone = anna.phone().id();
    assert_eq!(names.device(&phone), Some(&name("Annas Telefon")));
    // How Anna called him in the invitation.
    assert_eq!(names.person(&member), Some(&name("Bob Kurz")));
    assert_eq!(names.mail(&member), Some(&name("bob@example.org")));
    assert!(names.damaged().is_empty());

    let all = anna.all_that_the_servers_have();
    for text in ["Bob", "Kurz", "example.org"] {
        let has_it = |bytes: &Vec<u8>| bytes.windows(text.len()).any(|at| at == text.as_bytes());
        assert!(!all.iter().any(has_it), "{text}");
    }
}

#[test]
fn a_server_sees_no_name() {
    let mut anna = Anna::with_plans();
    let of_anna = anna.new.member();
    let sees = |anna: &Anna| anna.names_for(of_anna, &[&anna.person[0]], at(120));
    assert_eq!(sees(&anna).person(&of_anna), Some(&name("Anna Weiss")));
    let all = anna.all_that_the_servers_have();
    for text in ["Anna", "Weiss", "example.org", "Telefon"] {
        let has_it = |bytes: &Vec<u8>| bytes.windows(text.len()).any(|at| at == text.as_bytes());
        assert!(!all.iter().any(has_it), "{text}");
    }

    // A key of its own, which it seals to her, is not the one that the first entry names. It lies in the only place that there is
    // for her, and she says so.
    let hers = anna.wraps.iter().position(|wrap| wrap.of == KeyOf::Names);
    anna.wraps.remove(hers.unwrap());
    let server = OwnDevice::draw(&mut drawn(48)).unwrap();
    let own = NamesKey::of(&anna.new.account(), Secret::from_bytes([7; 32]));
    let team = anna.log(at(120)).at(at(120));
    let to = team.member(&of_anna).unwrap().keys.clone().unwrap();
    let sealed = names_key_for(&own, &to, &server, at(120), &mut drawn(49)).unwrap();
    let place = sealed.at();
    anna.wraps.push(sealed);
    let names = sees(&anna);
    assert!(names.key().is_none());
    assert_eq!(names.person(&of_anna), None);
    let [damaged] = names.damaged() else {
        panic!("one envelope: {:?}", names.damaged());
    };
    assert_eq!((damaged.at, damaged.by), (place, server.id()));
}

/// Anna's laptop is stolen, so she has a new key. The key of the names stays the same for the life of the account, and her phone
/// seals it to her new key. It opens it with her key from before.
#[test]
fn after_a_new_key_the_names_are_still_there() {
    let mut anna = Anna::after_the_theft();
    let of_anna = anna.new.member();
    let now = at(210);
    let with_the_new = |anna: &Anna| {
        let names = anna.names_for(of_anna, &[&anna.person[0]], now);
        names.person(&of_anna).cloned()
    };
    assert_eq!(with_the_new(&anna), None);

    let (new, old) = (anna.person[0].duplicate(), anna.person[1].duplicate());
    // A server can name the key that the thief has. The log does not.
    assert_eq!(anna.gives_the_names_to(&[&old, &new], now), [key_of(&new)]);
    assert_eq!(with_the_new(&anna), Some(name("Anna Weiss")));
}

#[test]
fn a_name_is_one_line_that_can_be_shown() {
    assert_eq!(name("  Anna Müller ").as_str(), "Anna Müller");
    // A Persian name with U+200C, and pictures that are written with U+200D and U+FE0F.
    for text in [
        "می\u{200c}نا",
        "👩\u{200d}💻",
        "Team ❤\u{fe0f}",
        "O'Neill",
        "Dr. Ä",
    ] {
        assert_eq!(name(text).as_str(), text);
    }
    for text in ["", " \n ", "\u{200d}", "\u{200c}\u{fe0f}"] {
        assert_eq!(Name::new(text), Err(BadName::Empty), "{text:?}");
    }
    let longest = "a".repeat(NAME_MOST);
    assert_eq!(name(&longest).as_str(), longest);
    assert_eq!(Name::new(&format!("{longest}a")), Err(BadName::TooLong));
    for text in [
        "Anna\nMüller",
        "Anna\u{0}",
        "\u{202e}annA",
        "An\u{200b}na",
        "Anna\u{feff}!",
        "An\u{ad}na",
        "\u{61c}Anna",
        "\u{3164}",
        "Anna\u{e0041}",
    ] {
        assert_eq!(Name::new(text), Err(BadName::Hidden), "{text:?}");
    }
}

#[test]
fn a_name_does_not_get_into_a_log_file() {
    let names = EntryNames::Device {
        name: name("Annas Laptop"),
    };
    assert_eq!(format!("{names:?}"), "Device { name: Name(***) }");
}

#[test]
fn each_kind_of_names_is_read_as_it_was_written() {
    let person = |mail: Option<Name>, device: Option<Name>| EntryNames::Person {
        name: name("Anna"),
        mail,
        device,
    };
    let all = [
        person(None, None),
        person(Some(name("anna@example.org")), None),
        person(Some(name("anna@example.org")), Some(name("Laptop"))),
        EntryNames::Device {
            name: name("Laptop"),
        },
        EntryNames::Group {
            name: name("Vertrieb"),
        },
    ];
    for names in all {
        let read = EntryNames::from_value(&names.to_value());
        assert_eq!(read.unwrap(), names);
        let text = names.text().unwrap();
        assert_eq!(text.len(), 128, "a server sees no length of a name");
        assert_eq!(EntryNames::read(&text).unwrap(), names);
    }
}

#[test]
fn what_is_no_names_is_left_out() {
    let text = EntryNames::Group {
        name: name("Vertrieb"),
    }
    .text()
    .unwrap();
    let without_end: Vec<u8> = text
        .iter()
        .map(|b| if *b == 0x80 { 0 } else { *b })
        .collect();
    let bad: [&[u8]; 4] = [&[], &[0; 128], &[0x80], &without_end];
    for bad in bad {
        assert!(EntryNames::read(bad).is_err());
    }
    // Another program wrote a name with a new line in it.
    let odd = azlin_cbor::Value::Array(vec![
        azlin_cbor::Value::Uint(3),
        azlin_cbor::Value::Text("Vertrieb\nBerlin".into()),
    ]);
    assert!(EntryNames::from_value(&odd).is_err());
}
