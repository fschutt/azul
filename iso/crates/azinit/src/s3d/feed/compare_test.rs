//! Two lists are compared by parts, and what cannot be compared is never "the same".

use azlin_regbase::SpaceId;
use azlin_wire::ids::HeadNumber;
use azlin_wire::verbs::{SpaceRange, SpaceSpan};

use super::{differ, Own};

type Row = (SpaceId, Option<HeadNumber>);

fn space(number: u8) -> SpaceId {
    SpaceId::from_bytes([number; 16])
}

fn row(number: u8, head: u64) -> Row {
    (space(number), HeadNumber::new(head))
}

/// The hash over a part of a list, as the device makes it.
fn range(from: u8, to: u8, list: &[Row]) -> SpaceRange {
    let (from, to) = (space(from), space(to));
    let part = list.iter().filter(|(space, _)| (from..=to).contains(space));
    SpaceRange {
        from,
        to,
        fingerprint: SpaceRange::fingerprint_of(part.copied()),
    }
}

fn span(from: u8, to: u8) -> SpaceSpan {
    SpaceSpan {
        from: space(from),
        to: space(to),
    }
}

#[test]
fn only_the_parts_that_differ_come_back() {
    let device = [row(10, 1), row(20, 5), row(30, 0), row(40, 2)];
    // 20 has a newer head, and 35 is new
    let node = vec![row(10, 1), row(20, 6), row(30, 0), row(35, 1), row(40, 2)];
    let ranges = [
        range(0, 15, &device),
        range(16, 25, &device),
        range(26, 34, &device),
        range(35, 39, &device),
        range(40, 255, &device),
    ];
    let own = Own::Read(node);
    assert_eq!(differ(&ranges, &own), [span(16, 25), span(35, 39)]);
}

#[test]
fn both_ends_belong_to_a_part() {
    let list = vec![row(10, 1), row(20, 2)];
    let whole = [range(10, 20, &list)];
    assert_eq!(differ(&whole, &Own::Read(list.clone())), []);
    // one of the ends is missing here
    assert_eq!(
        differ(&whole, &Own::Read(vec![row(10, 1)])),
        [span(10, 20)]
    );
    assert_eq!(
        differ(&whole, &Own::Read(vec![row(20, 2)])),
        [span(10, 20)]
    );
}

#[test]
fn a_list_that_could_not_be_read_is_never_the_same() {
    let ranges = [range(0, 100, &[]), range(101, 255, &[])];
    assert_eq!(differ(&ranges, &Own::Read(Vec::new())), []);
    assert_eq!(
        differ(&ranges, &Own::NotRead),
        [span(0, 100), span(101, 255)]
    );
}

#[test]
fn a_part_that_ends_before_it_begins_is_never_the_same() {
    let upside_down = SpaceRange {
        from: space(9),
        to: space(3),
        fingerprint: SpaceRange::fingerprint_of([]),
    };
    let own = Own::Read(vec![row(5, 1)]);
    assert_eq!(differ(&[upside_down], &own), [span(9, 3)]);
}
