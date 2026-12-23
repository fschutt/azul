//! A gift comes whole, in order and as it was offered, or not at all.

use super::*;

fn bytes(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 7 % 251) as u8).collect()
}

/// Everything goes from one side to the other; how often the receiver asked.
fn send(data: &[u8]) -> (Step, usize) {
    let mut here = Incoming::new(data.len() as u32, hash_of(data)).expect("a size");
    let (mut from, mut asked) = (here.ask(), 1);
    loop {
        let mut next = None;
        for (at, part) in stretch(data, from) {
            match here.take(at as u32, part) {
                Step::Wait => {}
                Step::Ask(at) => next = Some(at),
                done => return (done, asked),
            }
        }
        from = next.expect("the stretch was whole");
        asked += 1;
    }
}

#[test]
fn it_comes_whole_whatever_its_size() {
    let stretch = GIFT_PART_BYTES * GIFT_STRETCH_PARTS;
    for (size, asks) in [(1, 1), (GIFT_PART_BYTES, 1), (GIFT_PART_BYTES + 1, 1), (stretch - 1, 1), (stretch, 1), (stretch + 1, 2), (3 * stretch + 5, 4)] {
        let data = bytes(size);
        assert_eq!(send(&data), (Step::Whole(data), asks), "{size}");
    }
}

#[test]
fn a_size_that_is_none_is_no_gift_and_a_size_alone_takes_no_memory() {
    assert_eq!(Incoming::new(0, [0; 32]), None);
    assert_eq!(Incoming::new(MAX_GIFT_BYTES as u32 + 1, [0; 32]), None);
    let gift = Incoming::new(MAX_GIFT_BYTES as u32, [0; 32]).expect("the largest there may be");
    assert_eq!((gift.got.capacity(), gift.percent()), (0, 0));
}

#[test]
fn what_is_out_of_order_too_much_or_something_else_is_thrown_away() {
    let data = bytes(1_000);
    let fresh = || {
        let mut g = Incoming::new(1_000, hash_of(&data)).expect("a size");
        g.ask();
        g
    };
    assert!(matches!(fresh().take(1, &data[1..]), Step::Broken(_)), "not where the last one ended");
    assert!(matches!(fresh().take(0, &[]), Step::Broken(_)), "nothing is no part");
    assert!(matches!(fresh().take(0, &bytes(1_001)), Step::Broken(_)), "more than was offered");
    assert!(matches!(Incoming::new(1_000, hash_of(&data)).expect("a size").take(0, &data), Step::Broken(_)), "before anybody asked");
    let mut g = fresh();
    assert_eq!(g.take(0, &data[..500]), Step::Wait);
    assert_eq!(g.percent(), 50);
    assert!(matches!(g.take(0, &data[..500]), Step::Broken(_)), "the same one twice");
    let mut other = data.clone();
    other[999] ^= 1;
    assert!(matches!(fresh().take(0, &other), Step::Broken(_)), "one bit is another");
    assert!(stretch(&data, 1_001).is_empty() && stretch(&data, 1_000).is_empty());
}
