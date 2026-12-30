//! Tests of the sealed names: who can open them, what an entry says about them, and what stays when the key goes
//! (planning/architecture.md section 5.9 "`sealed`" and section 5.17 "deleting that key shreds them").

use azlin_seams::sim::Rng;
use azlin_seams::{AccountId, AccountKind, Entropy, EntropyError, FakeSets, Hash48, Secret, Stamp};

use super::kit::{account, device, group, member};
use super::signed::{newest, trusted, SignedKit};
use super::waits_tests::notes;
use crate::admit::{Invalid, Refusal};
use crate::ops::{names_hash, About, Names, Op, SEALED_MAX};
use crate::proposal::{RawEntry, Signer};
use crate::replay::replay;
use crate::sealed::{open_names, seal_names, SealError, SealKey};
use crate::state::TeamState;

/// An entropy source for the tests: a seeded generator (the same seed, the same bytes).
struct SeededSource(Rng);

impl Entropy for SeededSource {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        self.0.fill_bytes(out);
        Ok(())
    }
}

/// An entropy source that is empty.
struct DrySource;

impl Entropy for DrySource {
    fn fill(&mut self, _out: &mut [u8]) -> Result<(), EntropyError> {
        Err(EntropyError::Exhausted)
    }
}

fn seal_key(n: u8) -> SealKey {
    SealKey::new(Secret::from_bytes([n; 32]))
}

fn seeded(seed: u64) -> SeededSource {
    SeededSource(Rng::new(seed))
}

/// The name of group `n`, sealed with key 7.
fn name_of(n: u8, name: &[u8], seed: u64) -> Vec<u8> {
    let about = About::Group(group(n));
    let sealed = seal_names(&seal_key(7), &account(), &about, name, &mut seeded(seed));
    sealed.expect("sealed").into_bytes()
}

/// The entry with which the owner makes group `n`, with this name.
fn makes_group(kit: &SignedKit, n: u8, sealed: Vec<u8>) -> RawEntry {
    let makes = Op::GroupCreate {
        group: group(n),
        parent: None,
    };
    kit.entry(Signer::Device(device(1)), makes, &[], Some(sealed))
}

/// What a device finds in these entries, from the first one on.
fn read_all(kit: &SignedKit, entries: &[RawEntry]) -> Result<TeamState, (usize, Refusal)> {
    let stamps: Vec<Stamp> = kit.log.iter().map(|(_, stamp)| *stamp).collect();
    replay(
        TeamState::empty(account()),
        entries,
        &FakeSets,
        &trusted(),
        kit.decoder(),
        &stamps,
        newest(&stamps),
    )
}

fn entries_of(kit: &SignedKit) -> Vec<RawEntry> {
    kit.log.iter().map(|(entry, _)| entry.clone()).collect()
}

#[test]
fn a_name_that_was_sealed_opens_again() {
    let key = seal_key(7);
    let mut source = seeded(1);
    let anna = About::Member(member(1));
    let plains: [&[u8]; 6] = [
        b"Engineering",
        b"",
        b"a",
        b"alice@example.org",
        &[0u8; 100],
        &[0xFFu8; 1000],
    ];
    for plain in plains {
        let sealed = seal_names(&key, &account(), &anna, plain, &mut source).expect("sealed");
        let opened = open_names(&key, &account(), &anna, sealed.bytes()).expect("opens");
        assert_eq!(opened.as_slice(), plain);
    }
    // The same name twice gives other bytes, so a server does not see that two groups have the same name.
    let sales = b"Sales and Support";
    let first = seal_names(&key, &account(), &anna, sales, &mut source).expect("sealed");
    let second = seal_names(&key, &account(), &anna, sales, &mut source).expect("sealed");
    assert_ne!(first.bytes(), second.bytes());
    assert_ne!(first.hash(), second.hash());
    assert!(!first.bytes().windows(5).any(|window| window == b"Sales"));
    // The randomness is a parameter: from the same bytes comes the same.
    assert_eq!(name_of(1, sales, 9), name_of(1, sales, 9));
}

#[test]
fn a_name_opens_for_nobody_else() {
    let key = seal_key(7);
    let anna = About::Member(member(1));
    let sealed = seal_names(&key, &account(), &anna, b"Anna", &mut seeded(2)).expect("sealed");
    let open = |key: &SealKey, account: &AccountId, about: About| {
        open_names(key, account, &about, sealed.bytes()).err()
    };
    assert_eq!(open(&key, &account(), anna), None);
    let refused = Some(SealError::Open);
    assert_eq!(open(&key, &account(), About::Member(member(2))), refused);
    // A device and a group with the same sixteen bytes as number.
    assert_eq!(open(&key, &account(), About::Device(device(1))), refused);
    assert_eq!(open(&key, &account(), About::Group(group(1))), refused);
    let another_account = AccountId::from_bytes([0x44; 16]);
    assert_eq!(open(&key, &another_account, anna), refused);
    assert_eq!(open(&seal_key(8), &account(), anna), refused);
}

#[test]
fn a_name_has_a_most_length_and_is_never_sealed_without_random_bytes() {
    let key = seal_key(7);
    let anna = About::Member(member(1));
    let room = SEALED_MAX.get() as usize - (1 + 24 + 16);
    let seal = |len: usize| seal_names(&key, &account(), &anna, &vec![5; len], &mut seeded(3));
    let biggest = seal(room).expect("fits");
    assert_eq!(biggest.bytes().len() as u64, SEALED_MAX.get());
    assert!(open_names(&key, &account(), &anna, biggest.bytes()).is_ok());
    assert_eq!(seal(room + 1).err(), Some(SealError::TooLong));
    assert_eq!(
        seal_names(&key, &account(), &anna, b"x", &mut DrySource).err(),
        Some(SealError::Entropy(EntropyError::Exhausted))
    );
    // The key never prints a byte.
    let text = format!("{key:?}");
    assert!(text.contains("***"));
    assert!(!text.contains("07"));
}

/// Mallory was in the company and still has the key of the names. A server that he broke into gives Bob the log with
/// "Accounting" beside the number of Mallory's group. The entry says which name belongs to it, so Bob's device
/// refuses it.
#[test]
fn another_name_beside_an_old_entry_is_refused() {
    let mut kit = SignedKit::new(AccountKind::Team);
    let entry = makes_group(&kit, 1, name_of(1, b"Friends of Mallory", 1));
    kit.push(entry.clone()).expect("admitted");
    let place = kit.log.len() - 1;
    assert!(read_all(&kit, &entries_of(&kit)).is_ok());

    let false_name = name_of(1, b"Accounting", 2);
    let read_with = |change: &dyn Fn(&mut RawEntry)| {
        let mut entries = entries_of(&kit);
        change(&mut entries[place]);
        read_all(&kit, &entries).err()
    };
    let refused = Some((place, Refusal::BadSignature));
    let bytes_alone = read_with(&|entry| entry.sealed = Some(false_name.clone()));
    assert_eq!(bytes_alone, refused, "the sealed name alone");
    let with_its_hash = read_with(&|entry| {
        entry.sealed = Some(false_name.clone());
        entry.names = Some(names_hash(&false_name));
    });
    assert_eq!(with_its_hash, refused, "with a hash that is not signed");
    // The signer named nobody, and the server brings a name.
    let place_of_the_first = 0;
    let mut entries = entries_of(&kit);
    entries[place_of_the_first].sealed = Some(false_name);
    assert_eq!(
        read_all(&kit, &entries).err(),
        Some((place_of_the_first, Refusal::BadSignature))
    );
}

/// A server gives the log and keeps a name back. That is no fault of whoever made the entry: the group is there, the
/// state is the one of all the others, and the device knows which name it has to ask another server for.
#[test]
fn a_name_that_a_server_holds_back_stops_no_reader() {
    let mut kit = SignedKit::new(AccountKind::Team);
    let sealed = name_of(1, b"Sales", 1);
    let entry = makes_group(&kit, 1, sealed.clone());
    kit.push(entry).expect("admitted");
    let mut entries = entries_of(&kit);
    entries.last_mut().expect("an entry").sealed = None;
    let read = read_all(&kit, &entries).expect("the log holds");
    assert_eq!(read.state_hash(), kit.state.state_hash());
    let row = read.groups().get(&group(1)).expect("the group");
    let name = row.name.as_ref().expect("the entry signs a name");
    assert_eq!((name.hash, name.sealed()), (names_hash(&sealed), None));
    let whole = kit.state.groups().get(&group(1)).expect("the group");
    assert_eq!(whole.name, Some(Names::of(sealed)));
}

#[test]
fn an_order_that_names_nobody_has_no_names() {
    let kit = SignedKit::new(AccountKind::Team);
    assert_eq!(notes().names_about(), None);
    let named = kit.entry(Signer::Device(device(1)), notes(), &[], Some(vec![7; 64]));
    assert!(matches!(
        kit.verdict(&named),
        Err(Refusal::Invalid(Invalid::Args(_)))
    ));
    let without = kit.entry(Signer::Device(device(1)), notes(), &[], None);
    assert_eq!(kit.verdict(&without), Ok(()));
}

/// An account is erased: its key of the names goes, and the log stays (planning/architecture.md section 5.17). No
/// name can be read any more, and a device can still check the log from the first entry on.
#[test]
fn the_log_of_an_erased_account_can_still_be_checked() {
    let key = seal_key(7);
    let mut kit = SignedKit::new(AccountKind::Team);
    let names: [(u8, &[u8]); 3] = [(1, b"Engineering"), (2, b"Sales"), (3, b"Anna's project")];
    for (n, name) in names {
        let entry = makes_group(&kit, n, name_of(n, name, u64::from(n)));
        kit.push(entry).expect("admitted");
    }
    let sealed_of = |n: u8| {
        let row = kit.state.groups().get(&group(n)).expect("the group");
        row.name.as_ref().and_then(Names::sealed).expect("a name")
    };
    for (n, name) in names {
        let about = About::Group(group(n));
        let opened = open_names(&key, &account(), &about, sealed_of(n)).expect("opens");
        assert_eq!(opened.as_slice(), name);
    }
    drop(key);
    let read = read_all(&kit, &entries_of(&kit)).expect("the log holds without the key");
    assert_eq!(read.state_hash(), kit.state.state_hash());
    for (n, _) in names {
        for guess in [0, 1, 8, 255] {
            let about = About::Group(group(n));
            assert_eq!(
                open_names(&seal_key(guess), &account(), &about, sealed_of(n)).err(),
                Some(SealError::Open)
            );
        }
    }
}

/// No server has the key, so none looks at what is inside: bytes that nobody can open are taken like good ones. The
/// readers show the number of the group then.
#[test]
fn a_server_takes_names_that_it_cannot_read() {
    let kit = SignedKit::new(AccountKind::Team);
    for sealed in [vec![0xAB; 100], vec![1; 41], b"not sealed at all".to_vec()] {
        assert_eq!(kit.verdict(&makes_group(&kit, 9, sealed)), Ok(()));
    }
    let hash: Hash48 = names_hash(b"");
    assert_eq!(makes_group(&kit, 9, Vec::new()).names, Some(hash));
}
