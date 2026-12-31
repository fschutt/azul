//! The bytes: what is no entry, what an entry can hold, and what comes back out of a note.

use azlin_cbor::{decode, encode, IntMap, IntMapBuilder, Limits, Map, Value};
use azlin_seams::{Hash48, RestoreEpoch};
use azlin_space_log::body::{MOST_LISTED, MOST_PACKS};
use azlin_space_log::testkit::{at, Person};
use azlin_space_log::{
    Before, Body, EntryName, EntryRef, Flaw, Kind, LogPoint, Losses, MakeError, NotTaken, Pack,
    Remembered, Replaced, Sealed, Unknown,
};

use crate::world::{number, World};

/// The two parts of an entry.
pub struct Parts {
    pub text: Vec<u8>,
    pub signatures: Vec<u8>,
}

impl Parts {
    pub fn of(entry: &[u8]) -> Parts {
        let value = decode(entry, &Limits::OBJECT).unwrap();
        let mut map = IntMap::new(&value).unwrap();
        Parts {
            text: map.req_bytes(2).unwrap().to_vec(),
            signatures: map.req_bytes(3).unwrap().to_vec(),
        }
    }

    /// The same entry with another number for its form.
    pub fn with_form(&self, form: u64) -> Vec<u8> {
        whole(form, &self.text, &self.signatures)
    }

    /// The same entry with another value for one key of its text, or with one key more.
    fn with_field(&self, key: u64, value: Value) -> Vec<u8> {
        let text = decode(&self.text, &Limits::OBJECT).unwrap();
        let mut entries = text.as_map().unwrap().clone().into_entries();
        entries.retain(|(name, _)| *name != Value::Uint(key));
        entries.push((Value::Uint(key), value));
        let text = Value::Map(Map::from_entries(entries).unwrap());
        whole(
            FORM,
            &encode(&text, &Limits::OBJECT).unwrap(),
            &self.signatures,
        )
    }
}

/// The form of an entry that every program writes today.
const FORM: u64 = 2;

fn whole(form: u64, text: &[u8], signatures: &[u8]) -> Vec<u8> {
    let entry = IntMapBuilder::new()
        .put(1, Value::Uint(form))
        .put(2, Value::Bytes(text.to_vec()))
        .put(3, Value::Bytes(signatures.to_vec()))
        .build()
        .unwrap();
    encode(&entry, &Limits::OBJECT).unwrap()
}

/// An entry of this text with these signatures.
pub fn with_signatures(parts: &Parts, signatures: &[u8]) -> Vec<u8> {
    whole(FORM, &parts.text, signatures)
}

/// A field that this program does not know may change what the entry means. So the entry is not read without it.
#[test]
fn a_field_that_nobody_knows_makes_an_entry_unreadable() {
    let mut world = World::new();
    let entry = world.anna_writes(1);
    let parts = Parts::of(world.log.bytes(&entry).unwrap());
    let more = parts.with_field(13, Value::Uint(1));
    // An entry of the form before this one had no word about what it takes away.
    let older = parts.with_form(1);
    for bytes in [more, older] {
        let entry = world.log.add_bytes(number(1), bytes).unwrap();
        assert_eq!(
            world.look(&entry),
            Err(NotTaken::NotKnown(Unknown::Unreadable))
        );
    }
}

fn sealed(what: u8) -> Sealed {
    Sealed::of(&[what])
}

fn pack(name: usize) -> Pack {
    let mut bytes = [0; 32];
    bytes[..8].copy_from_slice(&name.to_be_bytes());
    Pack {
        name: bytes,
        data: Sealed {
            len: u64::MAX,
            sum: sealed(1).sum,
        },
        index: Sealed {
            len: u64::MAX,
            sum: sealed(2).sum,
        },
    }
}

fn hashes(count: usize) -> Vec<Hash48> {
    let hash = |at: usize| {
        let mut bytes = [9; 48];
        bytes[..8].copy_from_slice(&at.to_be_bytes());
        Hash48::from_bytes(bytes)
    };
    (0..count).map(hash).collect()
}

/// The third entry of a log, with a hand put to it.
fn third(world: &mut World, change: impl Fn(&mut Body)) -> (Body, EntryRef) {
    let second = world.anna_writes(2);
    let mut body = world.log.change(&world.anna);
    change(&mut body);
    (body, second)
}

/// The maker refuses to sign an entry that makes no sense, and a reader does not take one that somebody signed all the same.
#[track_caller]
fn has_the_flaw(flaw: Flaw, change: impl Fn(&mut Body)) {
    let mut world = World::new();
    let (body, second) = third(&mut world, change);
    assert_eq!(
        world.log.add(&world.anna, &body),
        Err(MakeError::Flaw(flaw))
    );
    world.log.go_back_to(&second);
    let entry = world.log.add_as_it_is(&world.anna, &body).unwrap();
    assert_eq!(
        world.look(&entry),
        Err(NotTaken::NotKnown(Unknown::Flaw(flaw)))
    );
}

fn an_entry_at(at: u64, hash: u8) -> EntryRef {
    EntryRef {
        point: LogPoint {
            number: number(at),
            hash: Hash48::from_bytes([hash; 48]),
        },
        name: EntryName::from_bytes([hash; 16]),
        replaced: Replaced::Head(Hash48::from_bytes([hash; 48])),
    }
}

fn checkpoint(start: EntryRef, listed: Vec<Hash48>) -> Kind {
    Kind::Checkpoint {
        start,
        listed,
        origins: sealed(3),
    }
}

fn change(taken: u64, of: u64) -> Kind {
    Kind::Change {
        rows: sealed(4),
        losses: Losses {
            taken,
            ..Losses::none(of)
        },
    }
}

fn set_back(to: EntryRef) -> Kind {
    Kind::SetBack {
        to,
        losses: Losses::none(0),
    }
}

#[test]
fn an_entry_that_makes_no_sense_is_not_made_and_not_read() {
    has_the_flaw(Flaw::NotAbove, |body| body.number = number(2));
    has_the_flaw(Flaw::MergeOrder, |body| {
        body.before = Before::Merged(an_entry_at(2, 5), an_entry_at(2, 4));
    });
    has_the_flaw(Flaw::MergeOrder, |body| {
        body.before = Before::Merged(an_entry_at(2, 5), an_entry_at(2, 5));
    });
    has_the_flaw(Flaw::PackTwice, |body| {
        body.replaced = body.added.clone();
    });
    has_the_flaw(Flaw::NothingBefore, |body| {
        body.before = Before::First;
        body.kind = Kind::Compaction { origins: sealed(3) };
    });
    has_the_flaw(Flaw::NothingBefore, |body| {
        body.before = Before::First;
        body.kind = checkpoint(an_entry_at(1, 1), Vec::new());
    });
    let before = |body: &Body| body.before.entries().next().unwrap().hash();
    has_the_flaw(Flaw::ListedTwice, |body| {
        body.kind = checkpoint(an_entry_at(1, 1), vec![before(body), before(body)]);
    });
    // The list leaves out the entry before.
    has_the_flaw(Flaw::ListedNotBefore, |body| {
        body.kind = checkpoint(an_entry_at(1, 1), hashes(1));
    });
    has_the_flaw(Flaw::ListedNotBefore, |body| {
        body.kind = checkpoint(an_entry_at(3, 1), vec![before(body)]);
    });
    has_the_flaw(Flaw::MoreThanThere, |body| body.kind = change(4, 3));
    // The first entry of a space has nothing that it could take away.
    has_the_flaw(Flaw::MoreThanThere, |body| {
        body.before = Before::First;
        body.kind = change(0, 1);
    });
    // The entry before has number 2. This is another one with that number, or one that comes later.
    has_the_flaw(Flaw::SpeaksOfALaterOne, |body| {
        body.kind = set_back(an_entry_at(2, 9));
    });
    has_the_flaw(Flaw::SpeaksOfALaterOne, |body| {
        body.kind = Kind::Yes {
            to: an_entry_at(3, 9),
            passkey: None,
        };
    });
    has_the_flaw(Flaw::SpeaksOfALaterOne, |body| {
        body.before = Before::First;
        body.kind = set_back(an_entry_at(1, 9));
    });
}

#[test]
fn an_entry_holds_as_much_as_its_limits_say_and_not_more() {
    let mut world = World::new();
    let before = world.anna_writes(1);
    let full = |packs: usize, listed: usize| {
        move |body: &mut Body| {
            body.added = (0..packs / 2).map(pack).collect();
            body.replaced = (packs / 2..packs).map(pack).collect();
            let mut list = hashes(listed - 1);
            list.push(before.hash());
            body.kind = checkpoint(an_entry_at(1, 1), list);
        }
    };
    let mut body = world.log.change(&world.anna);
    full(MOST_PACKS, MOST_LISTED)(&mut body);
    let entry = world.log.add(&world.anna, &body).unwrap();
    assert_eq!(world.taken(&entry).body(), &body);
    full(MOST_PACKS + 1, MOST_LISTED)(&mut body);
    assert_eq!(body.sound(), Err(Flaw::Packs));
    full(MOST_PACKS, MOST_LISTED + 1)(&mut body);
    assert_eq!(body.sound(), Err(Flaw::Listed));
}

#[test]
fn an_entry_is_signed_only_with_the_key_that_it_names() {
    let mut world = World::new();
    let body = world.log.change(&world.anna);
    let (named, given) = (world.anna.author().signer, world.bob.author().signer);
    assert_eq!(
        world.log.add(&world.bob, &body),
        Err(MakeError::OtherKey { named, given })
    );
}

/// Every kind of entry comes back as it was written.
#[test]
fn an_entry_says_the_same_after_it_was_written_and_read() {
    let guest = Person::guest(4, 6, 12).unwrap();
    let mut world = World::new();
    world.people.let_in(&guest, 0);
    let first = world.anna_writes(1);
    let kinds = [
        change(0, 5),
        change(5, 5),
        Kind::Compaction { origins: sealed(2) },
        checkpoint(first, Vec::new()),
    ];
    for kind in kinds {
        world.log.go_back_to(&first);
        let mut body = world.log.change(&guest);
        body.position = at(3, 9);
        body.kind = kind;
        let entry = world.log.add(&guest, &body).unwrap();
        assert_eq!(world.taken(&entry).body(), &body);
    }
}

#[test]
fn a_head_has_one_form() {
    let entry = an_entry_at(167, 0x3f);
    let value = entry.to_head_value();
    assert_eq!(EntryRef::from_head_value(&value), Ok(entry));
    let name = "3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f";
    assert_eq!(entry.object(), format!("log/00000000000000a7-{name}"));
    let longer = [value.as_slice(), &[0]].concat();
    for bytes in [longer.as_slice(), &value[..value.len() - 1], &[]] {
        assert_eq!(EntryRef::from_head_value(bytes), Err(Unknown::HeadValue));
    }
}

#[test]
fn a_note_comes_back_as_it_was_and_a_damaged_one_does_not() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let first = world.taken(&first).remember();
    let mut newest = None;
    for (person, account, place) in [(4, 6, 12), (4, 6, 14), (5, 8, 3)] {
        let guest = Person::guest(person, account, place).unwrap();
        world.people.let_in(&guest, 0);
        let mut body = world.log.change(&guest);
        body.position = at(3, 9);
        newest = Some(world.log.add(&guest, &body).unwrap());
    }
    let newest = world.taken(&newest.unwrap());
    let with_guests = world.walk(&first, &newest, |walk| walk.remember()).unwrap();
    // This one knows three entries only from the list of the checkpoint.
    let checkpoint = world.anna_writes_a_checkpoint(first.entry());
    let checkpoint = world.taken(&checkpoint);
    let with_a_list = world
        .walk(&first, &checkpoint, |walk| walk.remember())
        .unwrap();
    for note in [with_guests, with_a_list] {
        let bytes = note.to_bytes();
        assert_eq!(Remembered::from_bytes(&bytes).as_ref(), Ok(&note));
        for end in 0..bytes.len() {
            assert_eq!(
                Remembered::from_bytes(&bytes[..end]),
                Err(Unknown::Note),
                "{end} bytes of the note"
            );
        }
    }
}

/// Two entries that differ in nothing but one field have two hashes, and the hash of an entry covers its signatures.
#[test]
fn the_same_entry_signed_twice_is_two_entries() {
    let mut world = World::new();
    let body = world.log.change(&world.anna);
    let one = world.log.add(&world.anna, &body).unwrap();
    let two = world.log.add(&world.anna, &body).unwrap();
    assert_ne!(one.hash(), two.hash());
    assert_eq!(world.taken(&one).body(), world.taken(&two).body());
    assert_eq!(body.restore_epoch, RestoreEpoch::ZERO);
}
