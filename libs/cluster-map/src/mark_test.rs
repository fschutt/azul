use super::*;
use crate::fixture::{even, grid, map_key};
use crate::map::Rule;

fn mark(number: u64, hash: u8) -> MapMark {
    MapMark::of(number, MapHash::from_bytes([hash; 48])).unwrap()
}

/// RED when the hash that stands for "no map before this one" passes as a map: a server without a map would then name one.
#[test]
fn a_map_mark_with_the_hash_of_no_map_is_refused() {
    assert_eq!(
        MapMark::new(MapEpoch::FIRST, MapHash::NONE),
        Err(NoMark::NoHash)
    );
    assert_eq!(
        MapMark::of(0, MapHash::from_bytes([1; 48])),
        Err(NoMark::NoNumber)
    );
}

/// The form in a file and in the messages between the servers, written by hand. RED when a mark without a hash, with the hash of no map or
/// with a field that nobody knows is read.
#[test]
fn a_map_mark_reads_only_with_its_number_and_its_hash() {
    let hash = "05".repeat(48);
    let text = format!(r#"{{"number":7,"hash":"{hash}"}}"#);
    assert_eq!(serde_json::to_string(&mark(7, 5)).unwrap(), text);
    assert_eq!(serde_json::from_str::<MapMark>(&text).unwrap(), mark(7, 5));
    let zeros = "0".repeat(96);
    for other in [
        "7".to_string(),
        r#"{"number":7}"#.to_string(),
        format!(r#"{{"hash":"{hash}"}}"#),
        format!(r#"{{"number":0,"hash":"{hash}"}}"#),
        format!(r#"{{"number":7,"hash":"{zeros}"}}"#),
        format!(r#"{{"number":7,"hash":"{hash}","more":1}}"#),
    ] {
        assert!(serde_json::from_str::<MapMark>(&other).is_err(), "{other}");
    }
}

/// RED when two different maps with one number count as the same map, or one of them as the newer one.
#[test]
fn two_maps_with_one_number_are_neither_the_same_nor_newer() {
    assert_eq!(mark(7, 1).beside(&mark(7, 1)), Beside::Same);
    assert_eq!(
        mark(7, 1).beside(&mark(7, 2)),
        Beside::AnotherWithThisNumber
    );
    assert_eq!(
        mark(7, 2).beside(&mark(7, 1)),
        Beside::AnotherWithThisNumber
    );
    assert_eq!(mark(7, 9).beside(&mark(8, 1)), Beside::Older);
    assert_eq!(mark(8, 1).beside(&mark(7, 9)), Beside::Newer);
    assert_eq!(mark(7, 5).to_string(), "7 (05050505)");
}

/// A row, what a server keeps of it and what an app opened name the same map. RED when one of them takes the hash that somebody wrote
/// beside the text for the hash of the text.
#[test]
fn a_row_and_what_a_server_keeps_of_it_have_the_mark_of_the_signed_text() {
    let map = grid(1, 3, 1, Rule::ONE_SERVER, even);
    let mut row = map_key(0).sign(&map).unwrap();
    let want = MapMark::new(MapEpoch::FIRST, MapHash::of(&row.body)).unwrap();
    assert_eq!(MapMemory::of(&row, &map).mark(), Ok(want));
    row.hash = "05".repeat(48);
    assert_eq!(row.mark(), Ok(want));
    row.epoch = 0;
    assert_eq!(row.mark(), Err(NoMark::NoNumber));
}
