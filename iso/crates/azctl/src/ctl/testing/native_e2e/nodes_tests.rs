//! What the end-to-end tests read in the log of a node.

use super::*;

/// The lines come from the node's own type, so another wording there shows here.
#[test]
fn the_words_of_a_node_about_its_locks_are_understood() {
    use azinit::contract::started::Locks as Said;
    let log = |said: Said| {
        format!("[n1] 05:12:03 INFO azlin::limits open files: up to 65536\n[n1] 05:12:03 INFO azlin::locks {said}\n")
    };
    let closed = Says::read(&log(Said::Closed { landlock: 6 }));
    assert_eq!(closed.locks, Some(Locks::Closed { landlock: 6 }));
    let open = Says::read(&log(Said::NotOnThisSystem));
    assert!(matches!(open.locks, Some(Locks::Open(_))), "{open:?}");
    assert_eq!(Says::read("[n1] INFO azlin::limits nothing\n").locks, None);
}

#[test]
fn the_address_of_the_open_door_is_read() {
    let says = Says::read("[n2] 05:12:03 INFO azlin::native azlin/1: open on 127.0.0.1:12612\n");
    assert_eq!(says.door, Some(([127, 0, 0, 1], 12612).into()));
    assert_eq!(Says::read("azlin/1: open on nothing\n").door, None);
}

#[test]
fn a_role_says_whether_a_server_votes() {
    assert_eq!(votes(RaftRole::Follower), Some(true));
    assert_eq!(votes(RaftRole::Learner), Some(false));
    // one that takes no part fits neither what the map says of a voter nor of the others
    assert_eq!(votes(RaftRole::Shutdown), None);
}

/// Only the pieces of the one disk go, and the disk stays who it is.
#[test]
fn a_disk_is_emptied_by_its_number_in_the_map() {
    let node = tempfile::tempdir().unwrap();
    std::fs::write(node.path().join("s3d.log"), "").unwrap();
    let shards = |bay: u32| volume::shard_dir(&node.path().join(format!("azlin-data{bay}")));
    for (bay, disk) in [(0, 4), (1, 14)] {
        std::fs::create_dir_all(shards(bay)).unwrap();
        std::fs::write(shards(bay).join(DISK_ID_FILE), format!("{disk}\n")).unwrap();
        for number in [1, 2] {
            std::fs::write(volume::volume_path(&shards(bay), number), "x").unwrap();
        }
    }
    assert_eq!(empty_disk(node.path(), 4), Ok(2));
    let left = |bay| volume::volume_numbers(&shards(bay)).unwrap();
    assert_eq!((left(0), left(1)), (vec![], vec![1, 2]));
    assert!(shards(0).join(DISK_ID_FILE).exists());
    // nothing was taken, so whatever comes back afterwards proves nothing
    assert!(empty_disk(node.path(), 4).is_err());
    assert!(empty_disk(node.path(), 5).is_err());
}
