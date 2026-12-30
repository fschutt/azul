//! The names in the team log: what is sealed, what a server sees, and who reads them.

use std::collections::BTreeSet;

use azlin_keys::strong::{names::NamesKey, recovery::WayForm, KeyBundle};
use azlin_regbase::Written;
use azlin_seams::{AccountKind, KeyId, MemberId, Secret, Stamp};
use azlin_wire::verbs::{KeyOf, MissingWrap, WrapKind};

use super::{
    names::{names_key_for, BadName, EntryNames, Name, Names, NAME_MOST},
    space_test::{at, drawn, key_of, name, Anna},
};
use crate::{
    enroll::{Inside, InvitedAs, NewInvitation, NewPerson, OwnDevice, SeenAnswer},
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
