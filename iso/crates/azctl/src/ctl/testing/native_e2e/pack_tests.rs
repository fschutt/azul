//! The packs of the test: repeatable, and sealed so that a node takes them.

use super::*;
use azlin_content::pack::check_new_pack;
use azlin_sync_node::HeadValue;

const SPACE: SpaceId = SpaceId::from_bytes([7; 16]);

/// A second process has to go on with the same pack: another byte would be another pack, and "it is there
/// once" could not be tested.
#[test]
fn the_same_number_gives_the_same_bytes_and_another_number_others() {
    let first = seal(SPACE, 3, 600_000).unwrap();
    assert_eq!(first.bytes(), seal(SPACE, 3, 600_000).unwrap().bytes());
    let other = seal(SPACE, 4, 600_000).unwrap();
    assert_ne!(first.id(), other.id());
    assert!(first.bytes().len() >= 600_000);
}

/// The largest pack that the plan of the kills asks for fits, and passes what a node checks.
#[test]
fn a_pack_of_the_plan_is_one_that_a_node_takes() {
    let pack = seal(SPACE, 1, 3_600_000).unwrap();
    check_new_pack(pack.bytes(), pack.len()).unwrap();
    assert!(
        seal(SPACE, 1, 5_000_000).is_err(),
        "more than one pack holds"
    );
}

fn entry(number: u8, hash: u8) -> EntryRef {
    let bytes = [&[0, 0, 0, 0, 0, 0, 0, number][..], &[hash; 48]].concat();
    EntryRef::of(&HeadValue::new(bytes)).unwrap()
}

/// A reader has only the head, and that is enough to open the entry. Under another head, in another space or
/// with another byte it stays shut.
#[test]
fn an_entry_opens_with_its_own_head_and_with_no_other() {
    let bytes: Vec<u8> = (0..7_600u32).map(|n| (n % 251) as u8).collect();
    let pack = seal_entry(SPACE, &entry(3, 9), &bytes).unwrap();
    check_new_pack(pack.bytes(), pack.len()).unwrap();
    let again = seal_entry(SPACE, &entry(3, 9), &bytes).unwrap();
    assert_eq!(
        pack.bytes(),
        again.bytes(),
        "a second try is the same object"
    );

    let opened = |space, entry: &EntryRef, pack: &[u8]| open_entry(space, entry, pack);
    assert_eq!(opened(SPACE, &entry(3, 9), pack.bytes()), Ok(bytes));
    assert!(opened(SPACE, &entry(4, 9), pack.bytes()).is_err());
    assert!(opened(SPACE, &entry(3, 8), pack.bytes()).is_err());
    let elsewhere = SpaceId::from_bytes([8; 16]);
    assert!(opened(elsewhere, &entry(3, 9), pack.bytes()).is_err());
    for at in [0, 30, pack.bytes().len() / 2, pack.bytes().len() - 1] {
        let mut changed = pack.bytes().to_vec();
        changed[at] ^= 1;
        assert!(opened(SPACE, &entry(3, 9), &changed).is_err(), "byte {at}");
    }
    assert!(opened(SPACE, &entry(3, 9), &[]).is_err());
}
