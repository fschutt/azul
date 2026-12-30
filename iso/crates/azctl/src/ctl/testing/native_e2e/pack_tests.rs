//! The packs of the test: repeatable, and sealed so that a node takes them.

use super::*;
use azlin_content::pack::check_new_pack;
use azlin_space_log::testkit::{Log, Person};

const SPACE: SpaceId = SpaceId::from_bytes([7; 16]);
const SHORT: ByteSize = ByteSize::kb(600);

/// A second process has to go on with the same pack: another byte would be another pack, and "it is there
/// once" could not be tested.
#[test]
fn the_same_number_gives_the_same_bytes_and_another_number_others() {
    let first = seal(SPACE, 3, SHORT).unwrap();
    assert_eq!(first.bytes(), seal(SPACE, 3, SHORT).unwrap().bytes());
    let other = seal(SPACE, 4, SHORT).unwrap();
    assert_ne!(first.id(), other.id());
    assert!(first.bytes().len() >= 600_000);
}

/// The largest pack that the plan of the kills asks for fits, and passes what a node checks.
#[test]
fn a_pack_of_the_plan_is_one_that_a_node_takes() {
    let pack = seal(SPACE, 1, ByteSize::kb(3_600)).unwrap();
    check_new_pack(pack.bytes(), pack.len()).unwrap();
    assert!(
        seal(SPACE, 1, ByteSize::mb(5)).is_err(),
        "more than one pack holds"
    );
}

/// A reader has only the head, and that is enough to open the entry. Under another head, in another space or
/// with another byte it stays shut.
#[test]
fn an_entry_opens_with_its_own_head_and_with_no_other() {
    let anna = Person::new(1).unwrap();
    let mut log = Log::new(7);
    let entry = log.add(&anna, &log.change(&anna)).unwrap();
    let later = log.add(&anna, &log.change(&anna)).unwrap();
    let bytes = log.bytes(&entry).unwrap().to_vec();
    let pack = seal_entry(SPACE, &entry, &bytes).unwrap();
    check_new_pack(pack.bytes(), pack.len()).unwrap();
    let again = seal_entry(SPACE, &entry, &bytes).unwrap();
    assert_eq!(
        pack.bytes(),
        again.bytes(),
        "a second try is the same object"
    );

    assert_eq!(open_entry(SPACE, &entry, pack.bytes()), Ok(bytes));
    let other_point = EntryRef {
        point: later.point,
        ..entry
    };
    let other_name = EntryRef {
        name: later.name,
        ..entry
    };
    for other in [later, other_point, other_name] {
        assert!(
            open_entry(SPACE, &other, pack.bytes()).is_err(),
            "{other:?}"
        );
    }
    let elsewhere = SpaceId::from_bytes([8; 16]);
    assert!(open_entry(elsewhere, &entry, pack.bytes()).is_err());
    for at in [0, 30, pack.bytes().len() / 2, pack.bytes().len() - 1] {
        let mut changed = pack.bytes().to_vec();
        changed[at] ^= 1;
        assert!(open_entry(SPACE, &entry, &changed).is_err(), "byte {at}");
    }
    assert!(open_entry(SPACE, &entry, &[]).is_err());
}
