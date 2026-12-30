//! The bytes of an entry, of its list and of a head, each written by hand from the table of the protocol. Two programs that sign the same
//! change have to sign the same bytes, so this test is red when a field gets another number or another form.

use azlin_regbase::{PasskeyDocument, PasskeyId, PasskeyProof, PasskeySignature, Place};
use azlin_seams::{AccountId, ChainSeq, Epoch, Hash48, RestoreEpoch, SpaceId, UnixTime};
use azlin_space_log::testkit::{Log, Person};
use azlin_space_log::{
    named_body, Before, Body, Entries as _, EntryName, EntryRef, FilesRoot, Home, Kind, LogPoint,
    Losses, NotTaken, Pack, PathHash, Position, Row, RowList, Sealed, Unknown, VersionId,
};

use crate::forms::Parts;
use crate::world::{number, World};

/// `count` times the byte `fill`, as hex digits.
fn many(fill: u8, count: usize) -> String {
    format!("{fill:02x}").repeat(count)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The digits without the spaces that make them easier to read.
fn digits(text: &str) -> String {
    text.split_whitespace().collect()
}

fn hash(fill: u8) -> Hash48 {
    Hash48::from_bytes([fill; 48])
}

fn entry(at: u64, fill: u8) -> EntryRef {
    EntryRef {
        point: LogPoint {
            number: number(at),
            hash: hash(fill),
        },
        name: EntryName::from_bytes([fill; 16]),
    }
}

/// The number is lower than 24, so it is one byte.
fn entry_digits(at: u8, fill: u8) -> String {
    let (hash, name) = (many(fill, 48), many(fill, 16));
    format!("a3 01 {at:02x} 02 5830{hash} 03 50{name}")
}

const fn sealed(len: u64, fill: u8) -> Sealed {
    Sealed {
        len,
        sum: Hash48::from_bytes([fill; 48]),
    }
}

fn place(seq: u64, fill: u8, restores: u64) -> Place {
    Place {
        seq: ChainSeq::new(seq),
        hash: hash(fill),
        restores: RestoreEpoch::new(restores),
    }
}

/// The third entry of a space, with a pack.
fn body(person: &Person, kind: Kind) -> Body {
    Body {
        space: SpaceId::from_bytes([7; 16]),
        number: number(3),
        before: Before::After(entry(2, 0xAA)),
        root: FilesRoot::from_bytes([0x11; 32]),
        added: vec![Pack {
            name: [0x21; 32],
            data: sealed(1_000, 0x22),
            index: sealed(200, 0x23),
        }],
        replaced: Vec::new(),
        author: person.author(),
        position: Position {
            space_chain: place(7, 0xC1, 0),
            team_log: place(9, 0xC2, 1_798_700_000),
        },
        key_epoch: Epoch::FIRST,
        restore_epoch: RestoreEpoch::ZERO,
        made_at: UnixTime::from_secs(1_800_000_000),
        kind,
    }
}

/// The text of [`body`] with this account of the author and this kind.
fn body_digits(person: &Person, home: &str, kind: &str) -> String {
    let author = person.author();
    digits(&format!(
        "ac 01 50{space} 02 03 03 82 02 {before} 04 5820{root} \
         05 81 a3 01 5820{pack} 02 a2 01 1903e8 02 5830{data} 03 a2 01 18c8 02 5830{index} \
         06 80 \
         07 a4 01 {home} 02 50{member} 03 50{device} 04 5830{key} \
         08 a2 01 a3 01 07 02 5830{members} 03 00 02 a3 01 09 02 5830{team} 03 1a6b35fbe0 \
         09 01 0a 00 0b 1a6b49d200 0c {kind}",
        space = many(7, 16),
        before = entry_digits(2, 0xAA),
        root = many(0x11, 32),
        pack = many(0x21, 32),
        data = many(0x22, 48),
        index = many(0x23, 48),
        member = hex(author.member.as_bytes()),
        device = hex(author.device.as_bytes()),
        key = hex(author.signer.as_bytes()),
        members = many(0xC1, 48),
        team = many(0xC2, 48),
    ))
}

/// Both ways: these are the bytes that are signed, and the entry is what stands in them.
#[track_caller]
fn is(person: &Person, home: &str, kind: Kind, expected: &str) {
    let body = body(person, kind);
    let mut log = Log::new(7);
    let stored = log.add(person, &body).unwrap();
    let bytes = log.bytes(&stored).unwrap();
    let Parts { text, signatures } = Parts::of(bytes);
    assert_eq!(hex(&text), body_digits(person, home, expected));
    // Around the text: the number of the form, and the signatures. Both are longer than 255 bytes.
    let around = format!(
        "a3 01 02 02 59{:04x}{} 03 59{:04x}{}",
        text.len(),
        hex(&text),
        signatures.len(),
        hex(&signatures)
    );
    assert_eq!(hex(bytes), digits(&around));
    let opened = log.opened(&stored);
    let read = named_body(opened.as_ref().map(Vec::as_slice), body.space, &stored);
    assert_eq!(read.as_ref(), Ok(&body));
}

fn proof() -> PasskeyProof {
    PasskeyProof {
        passkey: PasskeyId::new(vec![5]).unwrap(),
        client_data: PasskeyDocument::new(vec![6]).unwrap(),
        authenticator_data: PasskeyDocument::new(vec![7]).unwrap(),
        signature: PasskeySignature::new(vec![8]).unwrap(),
    }
}

const PROOF: &str = "82 02 a4 01 4105 02 4106 03 4107 04 4108";
const HERE: &str = "8101";

#[test]
fn a_change_has_these_bytes() {
    let anna = Person::new(1).unwrap();
    let kind = |confirmed| Kind::Change {
        rows: sealed(100, 0x31),
        losses: Losses {
            taken: 3,
            of: 10,
            confirmed,
        },
    };
    let rows = format!("a2 01 1864 02 5830{}", many(0x31, 48));
    let without = format!("83 01 {rows} a3 01 03 02 0a 03 8101");
    is(&anna, HERE, kind(None), &without);
    let with = format!("83 01 {rows} a3 01 03 02 0a 03 {PROOF}");
    is(&anna, HERE, kind(Some(proof())), &with);
}

/// He names the place in the log of his own account beside the two of the space.
#[test]
fn a_change_of_a_guest_has_these_bytes() {
    let guest = Person::guest(4, 6, 24).unwrap();
    let Home::Elsewhere { account, log } = guest.author().home else {
        panic!("a guest has another account");
    };
    assert_eq!(account, AccountId::from_bytes([6; 16]));
    let home = format!(
        "83 02 50{} a3 01 1818 02 5830{} 03 00",
        many(6, 16),
        hex(log.hash.as_bytes())
    );
    let kind = Kind::Compaction {
        origins: sealed(1, 0x32),
    };
    let expected = format!("82 02 a2 01 01 02 5830{}", many(0x32, 48));
    is(&guest, &home, kind, &expected);
}

#[test]
fn a_checkpoint_has_these_bytes() {
    let anna = Person::new(1).unwrap();
    let kind = Kind::Checkpoint {
        start: entry(1, 0xAB),
        listed: vec![hash(0xAA)],
        origins: sealed(1, 0x32),
    };
    let expected = format!(
        "84 03 {} 81 5830{} a2 01 01 02 5830{}",
        entry_digits(1, 0xAB),
        many(0xAA, 48),
        many(0x32, 48)
    );
    is(&anna, HERE, kind, &expected);
}

#[test]
fn a_way_back_and_a_yes_have_these_bytes() {
    let anna = Person::new(1).unwrap();
    let back = Kind::SetBack {
        to: entry(1, 0xAB),
        losses: Losses::none(10),
    };
    let to = entry_digits(1, 0xAB);
    let expected = format!("83 04 {to} a3 01 00 02 0a 03 8101");
    is(&anna, HERE, back, &expected);
    for (passkey, digits) in [(None, "8101"), (Some(proof()), PROOF)] {
        let yes = Kind::Yes {
            to: entry(1, 0xAB),
            passkey,
        };
        is(&anna, HERE, yes, &format!("83 05 {to} {digits}"));
    }
}

/// The three ways in which an entry stands to those before it.
#[test]
fn the_entries_before_have_these_bytes() {
    let anna = Person::new(1).unwrap();
    let kind = Kind::Change {
        rows: sealed(1, 0x31),
        losses: Losses::none(0),
    };
    let after = format!("03 82 02 {}", entry_digits(2, 0xAA));
    let two = format!(
        "03 83 03 {} {}",
        entry_digits(1, 0xAB),
        entry_digits(2, 0xAA)
    );
    let merged = Before::merged(entry(2, 0xAA), entry(1, 0xAB));
    for (before, expected) in [(Before::First, "03 81 01".to_owned()), (merged, two)] {
        let usual = body(&anna, kind.clone());
        let mut log = Log::new(7);
        let stored = log.add(&anna, &usual).unwrap();
        let text = hex(&Parts::of(log.bytes(&stored).unwrap()).text);
        let stored = log.add(&anna, &Body { before, ..usual }).unwrap();
        let other = hex(&Parts::of(log.bytes(&stored).unwrap()).text);
        assert_eq!(other, text.replacen(&digits(&after), &digits(&expected), 1));
    }
}

#[test]
fn a_list_of_rows_has_these_bytes() {
    let [one, two] = [b"one", b"two"].map(|pointer| VersionId::of(pointer));
    let from = PathHash::of(&["plans", "old.txt"]);
    let rows = RowList::new([
        Row::Moved { from, version: one },
        Row::Gone { was: two },
        Row::Changed { was: one, now: two },
        Row::New { now: one },
    ])
    .unwrap();
    let [one, two] = [one, two].map(|version| hex(version.hash().as_bytes()));
    let from = hex(from.hash().as_bytes());
    let expected = format!(
        "82 02 84 82 01 5830{one} 83 02 5830{one} 5830{two} 82 03 5830{two} 83 04 5830{from} 5830{one}"
    );
    assert_eq!(hex(&rows.to_bytes()), digits(&expected));
    assert_eq!(RowList::from_bytes(&rows.to_bytes()), Ok(rows));
    // The names of a path are hashed one by one, so two folders with other names are another path.
    assert_ne!(PathHash::of(&["a", "bc"]), PathHash::of(&["ab", "c"]));
}

#[test]
fn a_head_has_these_bytes() {
    let expected = format!("82 02 {}", entry_digits(7, 0xAA));
    assert_eq!(hex(&entry(7, 0xAA).to_head_value()), digits(&expected));
}

/// Both kinds need the entry of which they speak, and this program does not read it yet. So it does not take them.
#[test]
fn a_kind_without_a_check_is_not_taken() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let back = Kind::SetBack {
        to: first,
        losses: Losses::none(0),
    };
    let yes = Kind::Yes {
        to: first,
        passkey: None,
    };
    for kind in [back, yes] {
        world.log.go_back_to(&first);
        let entry = world.anna_writes_with(|body| body.kind = kind);
        let not_yet = Unknown::NotYet { number: number(2) };
        assert_eq!(world.look(&entry), Err(NotTaken::NotKnown(not_yet)));
    }
}
