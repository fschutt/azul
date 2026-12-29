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
