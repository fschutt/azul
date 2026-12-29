//! The packs of the test: repeatable, and sealed so that a node takes them.

use super::*;
use azlin_content::pack::check_new_pack;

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
