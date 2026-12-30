//! The parts of the list of spaces, the places in a file, and the wishes. The line itself is in `tests/changes.rs`.

use azlin_regbase::{LogIndex, MetaGroupEpoch, MetaGroupId};
use azlin_seams::SpaceId;
use azlin_wire::{
    body::Body,
    frame::{room, FRAME_PREFIX_BYTES},
    limits::RANGES_MOST,
    verbs::{Level, Position, WatchWish, Wish},
};

use super::{number, wishes, Places, Span};

/// `count` spaces that lie far from each other.
fn spaces(count: u128) -> Vec<SpaceId> {
    let far = u128::MAX / (count + 1);
    (1..=count)
        .map(|place| SpaceId::from_bytes((place * far).to_be_bytes()))
        .collect()
}

/// They are the whole of `of` together, and nothing stands in two of them.
fn assert_whole(parts: &[Span], of: Span) {
    assert_eq!(parts.first().map(|part| part.from), Some(of.from));
    assert_eq!(parts.last().map(|part| part.to), Some(of.to));
    for part in parts {
        assert!(part.from <= part.to, "{part:?}");
    }
    for two in parts.windows(2) {
        assert_eq!(two[0].to + 1, two[1].from);
    }
    assert!(parts.len() <= RANGES_MOST as usize);
}

#[test]
fn a_part_of_the_list_splits_without_a_gap() {
    for count in [1, 2, 127, 128, 256, 257, 3_000, 20_000] {
        let own = spaces(count);
        let mut parts = Span::ALL.split(&own);
        assert_whole(&parts, Span::ALL);
        // Three questions are enough for the most spaces that a device can name.
        for _ in 0..2 {
            let is_done = |part: &Span| part.within(&own).is_empty() || part.is_one();
            parts = parts
                .into_iter()
                .flat_map(|part| {
                    if is_done(&part) {
                        return vec![part];
                    }
                    let smaller = part.split(part.within(&own));
                    assert_whole(&smaller, part);
                    smaller
                })
                .collect();
        }
        let ones = parts
            .iter()
            .filter(|part| part.is_one() && part.within(&own).len() == 1);
        assert_eq!(ones.count(), own.len(), "{count}");
    }
}

#[test]
fn the_first_and_the_last_space_that_there_could_be_are_parts_of_their_own() {
    let ends = [
        SpaceId::from_bytes([0; 16]),
        SpaceId::from_bytes([0xff; 16]),
    ];
    let parts = Span::ALL.split(&ends);
    assert_whole(&parts, Span::ALL);
    let lengths: Vec<bool> = parts.iter().map(|part| part.is_one()).collect();
    assert_eq!(lengths, [true, false, true]);
    assert_eq!(number(ends[1]), u128::MAX);
}

#[test]
fn places_come_out_of_a_file_as_they_went_in() {
    let at = |group, index| Position {
        group: MetaGroupId::new(group),
        epoch: MetaGroupEpoch::new(2),
        index: LogIndex::new(index),
    };
    let places = Places(
        [at(0, 7), at(1, 90)]
            .into_iter()
            .map(|at| (at.group, at))
            .collect(),
    );
    let bytes = places.to_bytes().unwrap();
    assert_eq!(Places::from_bytes(&bytes), Some(places));
    assert_eq!(Places::from_bytes(&bytes[1..]), None);
    let none = Places::default();
    assert_eq!(Places::from_bytes(&none.to_bytes().unwrap()), Some(none));
}

#[test]
fn a_device_with_many_spaces_names_a_thousand_in_each_message() {
    let own = spaces(2_500);
    let all = wishes(own.iter().map(|space| (*space, Level::Sync))).unwrap();
    let (mut left, mut lengths, mut named) = (&all[..], Vec::new(), Vec::new());
    while !left.is_empty() {
        let (prefix, rest) = left.split_first_chunk::<FRAME_PREFIX_BYTES>().unwrap();
        let (wish, rest) = rest.split_at(room::<WatchWish>(*prefix).unwrap());
        let Wish::Spaces { wanted } = WatchWish::read(wish).unwrap().wish else {
            panic!("another wish");
        };
        lengths.push(wanted.as_slice().len());
        named.extend(wanted.as_slice().iter().map(|wanted| wanted.space));
        left = rest;
    }
    assert_eq!(lengths, [1_000, 1_000, 500]);
    assert_eq!(named, own);
    assert_eq!(wishes([]), Some(Vec::new()));
}
