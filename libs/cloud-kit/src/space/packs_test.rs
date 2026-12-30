use azlin_space_log::{
    testkit::{Log, Person},
    Pack, Sealed,
};

use super::*;

fn pack(name: u8) -> Pack {
    Pack {
        name: [name; 32],
        data: Sealed::of(&[name]),
        index: Sealed::of(&[name, name]),
    }
}

/// An entry that adds and replaces these packs.
fn body(added: &[u8], replaced: &[u8]) -> Body {
    let mut body = Log::new(1).change(&Person::new(1).unwrap());
    body.added = added.iter().copied().map(pack).collect();
    body.replaced = replaced.iter().copied().map(pack).collect();
    body
}

/// The first bytes of the names of the packs, and the entry that added each.
fn after(from: Vec<LivePack>, way: &[(u64, Body)]) -> Vec<(u8, u64)> {
    let live = go_forward(from, way);
    live.iter().map(|pack| (pack.name.bytes().unwrap()[0], pack.number)).collect()
}

#[test]
fn the_packs_of_a_state_are_those_that_were_added_and_not_replaced() {
    let way = [(4, body(&[7], &[1, 5])), (3, body(&[5, 6], &[])), (2, body(&[], &[])), (1, body(&[1, 2], &[]))];
    assert_eq!(after(Vec::new(), &way), [(2, 1), (6, 3), (7, 4)]);
}

#[test]
fn a_device_goes_on_from_the_packs_that_it_knows() {
    let known = go_forward(Vec::new(), &[(1, body(&[1, 2, 3], &[]))]);
    assert_eq!(after(known.clone(), &[]), [(1, 1), (2, 1), (3, 1)]);
    let way = [(3, body(&[9], &[4])), (2, body(&[4], &[2]))];
    assert_eq!(after(known, &way), [(1, 1), (3, 1), (9, 3)]);
}
