use std::os::unix::ffi::OsStrExt as _;

use super::*;
use crate::testkit::HOSTILE;

#[test]
fn only_the_four_words_open_a_door() {
    for (word, door) in [("order", Door::Order), ("claim", Door::Claim), ("undo", Door::Undo), ("check", Door::Check)] {
        assert_eq!(Door::of(OsStr::new(word)), Some(door));
    }
    for word in HOSTILE.iter().chain(&["Order", "order ", "--order", "help"]) {
        assert_eq!(Door::of(OsStr::new(word)), None, "{word}");
    }
    assert_eq!(Door::of(OsStr::from_bytes(b"order\xff")), None);
}

#[test]
fn an_order_keeps_only_what_it_names() {
    assert_eq!(kernel::mask(&[]), 0);
    assert_eq!(kernel::mask(&[Right::Signals]), 1 << 5);
    let all = [Right::Files, Right::ChangeUser, Right::Network, Right::Signals, Right::LookIntoOthers];
    // no order can load a part of the kernel (16), mount (21) or give a program new rights (8, 31)
    assert_eq!(kernel::mask(&all) & (1 << 16 | 1 << 21 | 1 << 8 | 1 << 31), 0);
}
